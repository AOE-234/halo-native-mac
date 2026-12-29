// From decanter's host/k32_file.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <limits.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>
#include <sys/stat.h>
#include <sys/xattr.h>

char y0_game_name[64];
static char game_root[1024], user_root[1024];
static char more_roots[8][1024]; // folders of k32_file_allow
// Ours (files.rs): folders of C: that another part of the app looks after. 1 and the macOS path; 0 if it is none of
// them; -1, with the error set, if that part refuses the path.
int hn_w32_map_path(const char* full, char* host, uint64_t room);
static char cwd_win[1024];
static pthread_mutex_t file_m = PTHREAD_MUTEX_INITIALIZER;
static hobj* open_files;

size_t k32_wlen(const uint16_t* s) { size_t n = 0; while (s[n]) n++; return n; }

void k32_w2u(const uint16_t* w, char* out, size_t cap) {
    size_t o = 0;
    for (size_t i = 0; w && w[i] && o + 4 < cap; i++) {
        uint32_t cp = w[i];
        if (cp >= 0xd800 && cp < 0xdc00 && w[i + 1] >= 0xdc00 && w[i + 1] < 0xe000) { cp = 0x10000 + ((cp - 0xd800) << 10) + (w[i + 1] - 0xdc00); i++; }
        if (cp < 0x80) out[o++] = (char)cp;
        else if (cp < 0x800) { out[o++] = (char)(0xc0 | cp >> 6); out[o++] = (char)(0x80 | (cp & 63)); }
        else if (cp < 0x10000) { out[o++] = (char)(0xe0 | cp >> 12); out[o++] = (char)(0x80 | ((cp >> 6) & 63)); out[o++] = (char)(0x80 | (cp & 63)); }
        else { out[o++] = (char)(0xf0 | cp >> 18); out[o++] = (char)(0x80 | ((cp >> 12) & 63)); out[o++] = (char)(0x80 | ((cp >> 6) & 63)); out[o++] = (char)(0x80 | (cp & 63)); }
    }
    out[o] = 0;
}

size_t k32_u2w(const char* s, uint16_t* out, size_t cap) {
    size_t o = 0;
    const uint8_t* p = (const uint8_t*)s;
    while (*p && o + 1 < cap) {
        uint32_t cp;
        if (*p < 0x80) cp = *p++;
        else if ((*p & 0xe0) == 0xc0 && p[1]) { cp = (*p & 31) << 6 | (p[1] & 63); p += 2; }
        else if ((*p & 0xf0) == 0xe0 && p[1] && p[2]) { cp = (*p & 15) << 12 | (p[1] & 63) << 6 | (p[2] & 63); p += 3; }
        else if ((*p & 0xf8) == 0xf0 && p[1] && p[2] && p[3]) { cp = (*p & 7) << 18 | (p[1] & 63) << 12 | (p[2] & 63) << 6 | (p[3] & 63); p += 4; }
        else { cp = *p++; }
        if (cp >= 0x10000) { if (o + 2 >= cap) break; cp -= 0x10000; out[o++] = (uint16_t)(0xd800 + (cp >> 10)); out[o++] = (uint16_t)(0xdc00 + (cp & 0x3ff)); }
        else out[o++] = (uint16_t)cp;
    }
    out[o] = 0;
    return o;
}

uint32_t k32_errno(int e) {
    switch (e) {
    case ENOENT: return 2;
    case ENOTDIR: return 3;
    case EACCES: case EPERM: case EISDIR: return 5;
    case EEXIST: return 183;
    case ENOTEMPTY: return 145;
    case ENOSPC: return 112;
    case EBADF: return 6;
    case EMFILE: case ENFILE: return 4;
    case ENAMETOOLONG: return 206;
    case EXDEV: return 17;
    case EROFS: return 19;
    case EBUSY: return 32;
    case EINVAL: return 87;
    default: return 31;
    }
}

static uint64_t ts_to_ft(struct timespec t) { return ((uint64_t)t.tv_sec + 11644473600ull) * 10000000ull + (uint64_t)t.tv_nsec / 100; }

void k32_file_init(const char* name, const char* groot, const char* uroot) {
    snprintf(y0_game_name, sizeof y0_game_name, "%s", name);
    snprintf(game_root, sizeof game_root, "%s", groot);
    snprintf(user_root, sizeof user_root, "%s", uroot);
    snprintf(cwd_win, sizeof cwd_win, "C:\\%s", y0_game_name);
}
const char* k32_user_root(void) { return user_root; }
void k32_file_allow(const char* root) {
    for (int i = 0; i < 8; i++)
        if (!more_roots[i][0]) { snprintf(more_roots[i], sizeof more_roots[i], "%s", root); return; }
    y0_fatal("more than 8 folders of other parts");
}
void k32_set_cwd_from_exe(const char* exe_win_path) {
    const char* sl = strrchr(exe_win_path, '\\');
    if (sl && sl - exe_win_path > 2) snprintf(cwd_win, sizeof cwd_win, "%.*s", (int)(sl - exe_win_path), exe_win_path);
}

static int bad_name_char(char ch) { return ch == '<' || ch == '>' || ch == '"' || ch == '|' || ch == '?' || ch == '*' || (ch > 0 && ch < 32); }

static size_t full_path(const char* in, char* out, size_t cap, int* invalid) {
    char tmp[2048], buf[2048] = {0};
    if (invalid) *invalid = 0;
    snprintf(tmp, sizeof tmp, "%s", in);
    for (char* p = tmp; *p; p++) if (*p == '/') *p = '\\';
    const char* s = tmp;
    if (!strncmp(s, "\\\\?\\", 4) || !strncmp(s, "\\\\.\\", 4)) s += 4;
    if (s[0] == '\\')
        for (const char* q = s + 1; *q; q++)
            if (q[-1] == '\\' && ((q[0] | 32) >= 'a' && (q[0] | 32) <= 'z') && q[1] == ':' && q[2] == '\\') { s = q; break; }
    if (!strcasecmp(s, "nul") || !strcasecmp(s, "con")) { snprintf(out, cap, "\\\\.\\%s", s); return strlen(out); }
    if (((s[0] | 32) >= 'a' && (s[0] | 32) <= 'z') && s[1] == ':') {
        if (s[2] == '\\') snprintf(buf, sizeof buf, "%c:%s", s[0] & ~32, s + 2);
        else snprintf(buf, sizeof buf, "%s\\%s", cwd_win, s + 2);
    } else if (s[0] == '\\') snprintf(buf, sizeof buf, "%.2s%s", cwd_win, s);
    else snprintf(buf, sizeof buf, "%s\\%s", cwd_win, s);
    char* comp[256];
    int n = 0;
    char* save = NULL;
    if (buf[0] == 0 || buf[1] == 0 || buf[2] == 0) { if (invalid) *invalid = 1; out[0] = 0; return 0; }
    char* rest = buf + 3;
    char drive = buf[0];
    size_t len = strlen(buf);
    int trailing = len > 3 && buf[len - 1] == '\\';
    for (char* t = strtok_r(rest, "\\", &save); t; t = strtok_r(NULL, "\\", &save)) {
        size_t l = strlen(t);
        if (!strcmp(t, ".")) continue;
        if (!strcmp(t, "..")) { if (n) n--; continue; }
        while (l && (t[l - 1] == '.' || t[l - 1] == ' ')) t[--l] = 0;
        if (!l) continue;
        for (char* q = t; *q; q++) if (bad_name_char(*q) || *q == ':') { if (invalid) *invalid = 1; }
        if (n < 256) comp[n++] = t;
    }
    size_t o = (size_t)snprintf(out, cap, "%c:\\", drive);
    for (int i = 0; i < n && o < cap; i++) o += (size_t)snprintf(out + o, cap - o, "%s%s", i ? "\\" : "", comp[i]);
    if (trailing && n && o + 1 < cap) { out[o++] = '\\'; out[o] = 0; }
    return o;
}

static void winpath(char* full, char* out, size_t cap) {
    if (!strncmp(full, "\\\\.\\", 4)) { snprintf(out, cap, "/dev/null"); return; }
    for (char* p = full; *p; p++) if (*p == '\\') *p = '/';
    const char* s = full + 2;
    size_t gl = strlen(y0_game_name);
    if (s[0] == '/' && !strncasecmp(s + 1, y0_game_name, gl) && (s[gl + 1] == '/' || !s[gl + 1])) snprintf(out, cap, "%s%s", game_root, s + gl + 1);
    else if (!strncasecmp(s, "/users/player", 13) && (s[13] == '/' || !s[13])) snprintf(out, cap, "%s/home%s", user_root, s + 13);
    else snprintf(out, cap, "%s/c%s", user_root, s);
    size_t l = strlen(out);
    if (l > 1 && out[l - 1] == '/') out[l - 1] = 0;
}

static void ci_resolve(char* p) {
    struct stat st;
    if (!lstat(p, &st)) return;
    char out[2048] = "";
    char tmp[2048];
    snprintf(tmp, sizeof tmp, "%s", p);
    char* save = NULL;
    size_t o = 0;
    int missing = 0;
    for (char* t = strtok_r(tmp, "/", &save); t; t = strtok_r(NULL, "/", &save)) {
        char cand[2048];
        snprintf(cand, sizeof cand, "%s/%s", out, t);
        if (!missing && lstat(cand, &st)) {
            DIR* d = opendir(o ? out : "/");
            struct dirent* e;
            int found = 0;
            while (d && (e = readdir(d)))
                if (!strcasecmp(e->d_name, t)) { snprintf(cand, sizeof cand, "%s/%s", out, e->d_name); found = 1; break; }
            if (d) closedir(d);
            if (!found) missing = 1;
        }
        snprintf(out, sizeof out, "%s", cand);
        o = strlen(out);
    }
    snprintf(p, 1024, "%s", out);
}

// Only owned path buffers leave the turn. The mapper may canonicalize on disk.
static int resolve_host(char* full, char* hp) {
    int mapped = hn_w32_map_path(full, hp, 1024);
    if (mapped) return mapped > 0;
    winpath(full, hp, 1024);
    ci_resolve(hp);
    return 1;
}
static int copy_path(const char* in, char* full) {
    int invalid = 0;
    if (!in || !*in || strnlen(in, 2048) == 2048 || full_path(in, full, 2048, &invalid) >= 2048 || invalid) {
        SETERR(123);
        return 0;
    }
    return 1;
}
static int to_host(const char* in, char* hp) {
    char full[2048];
    return copy_path(in, full) && HN_WITHOUT_TURN(resolve_host(full, hp));
}

int k32_to_host(const char* in, char* hp) { return to_host(in, hp); }
static int lies_in(const char* real, const char* root) {
    size_t n = strlen(root);
    return n && !strncmp(real, root, n) && (real[n] == '/' || !real[n]);
}
static int may_write(const char* hp) {
    // The folder it really lies in, so that a link in the player's folder cannot lead back to the game's files.
    char path[1024], real[PATH_MAX] = {0}, root[PATH_MAX];
    struct stat st;
    snprintf(path, sizeof path, "%s", hp);
    int ok = user_root[0] && realpath(user_root, root) != NULL;
    if (ok && !lstat(path, &st) && S_ISLNK(st.st_mode)) ok = 0;
    // Folders that are not there yet are looked for further up.
    for (char* sl; ok && (sl = strrchr(path, '/')) && sl != path;) {
        *sl = 0;
        if (realpath(path, real)) break;
    }
    if (ok && lies_in(real, root)) return 1;
    for (int i = 0; ok && i < 8; i++) if (lies_in(real, more_roots[i])) return 1;
    SETERR(5);
    return 0;
}
int k32_may_write(const char* hp) { return HN_WITHOUT_TURN(may_write(hp)); }
static uint32_t missing_err(const char* hp) {
    char d[1024];
    snprintf(d, sizeof d, "%s", hp);
    char* sl = strrchr(d, '/');
    if (!sl) return 2;
    *sl = 0;
    struct stat st;
    if (stat(d[0] ? d : "/", &st) || !S_ISDIR(st.st_mode)) return 3;
    return 2;
}

#define ATTR_XA "com.y0.attrs"
static uint32_t attrs_of(const char* hp, const struct stat* st) {
    uint32_t a = 0;
    int dir = S_ISDIR(st->st_mode), ro = !(st->st_mode & S_IWUSR);
    if (getxattr(hp, ATTR_XA, &a, 4, 0, 0) == 4) {
        a &= ~0x11u;
        a |= (dir ? 0x10u : 0) | (ro ? 1u : 0);
        if (!a) a = 0x80;
        if (a != 0x80) a &= ~0x80u;
        return a;
    }
    return (dir ? 0x10u : 0x20u) | (ro && !dir ? 1u : 0);
}
static int set_attrs(const char* hp, uint32_t a) {
    struct stat st;
    if (stat(hp, &st)) { SETERR(k32_errno(errno)); return 0; }
    uint32_t keep = a & ~0x10u;
    if (keep == 0x80) keep = 0;
    setxattr(hp, ATTR_XA, &keep, 4, 0, 0);
    mode_t m = st.st_mode & 07777;
    if (!S_ISDIR(st.st_mode)) m = (a & 1) ? (m & ~(mode_t)0222) : (m | S_IWUSR);
    chmod(hp, m);
    return 1;
}

static uint32_t want_access(uint32_t a) {
    uint32_t r = 0;
    if (a & 0x80000000u) r |= 1;
    if (a & 0x40000000u) r |= 2;
    if (a & 0x10000000u) r |= 3 | 4;
    if (a & 0x20000000u) r |= 1;
    if (a & 0x0001) r |= 1;
    if (a & 0x0006) r |= 2;
    if (a & 0x10000) r |= 4;
    return r;
}

static int share_conflict(uint64_t dev, uint64_t ino, uint32_t acc, uint32_t share) {
    for (hobj* o = open_files; o; o = o->next_open) {
        if (o->dev != dev || o->ino != ino) continue;
        uint32_t oa = want_access(o->access);
        if ((acc & 1) && !(o->share & 1)) return 1;
        if ((acc & 2) && !(o->share & 2)) return 1;
        if ((acc & 4) && !(o->share & 4)) return 1;
        if ((oa & 1) && !(share & 1)) return 1;
        if ((oa & 2) && !(share & 2)) return 1;
        if ((oa & 4) && !(share & 4)) return 1;
    }
    return 0;
}
static int open_without_share(uint64_t dev, uint64_t ino, uint32_t need) {
    for (hobj* o = open_files; o; o = o->next_open)
        if (o->dev == dev && o->ino == ino && !(o->share & need)) return 1;
    return 0;
}

// Keep the share check, open and publication together. file_m is
// acquired and released entirely off the turn.
static hobj* open_host(char* full, uint32_t access, uint32_t share, uint32_t disp, uint32_t fa) {
    char hp[1024];
    if (!resolve_host(full, hp)) return NULL;
    if (!strcmp(hp, "/dev/null")) {
        hobj* o = k32_obj_new(H_FILE);
        o->fd = open("/dev/null", O_RDWR);
        if (o->fd < 0) { SETERR(k32_errno(errno)); free(o); return NULL; }
        SETERR(0);
        return o;
    }
    if (disp < 1 || disp > 5) { SETERR(87); return NULL; }
    struct stat st;
    int existed = stat(hp, &st) == 0;
    uint32_t acc = want_access(access);
    if (existed && S_ISDIR(st.st_mode)) {
        if (!(fa & 0x02000000u) || disp == 1 || disp == 2) { SETERR(disp == 1 ? 80 : 5); return NULL; }
        int fd = open(hp, O_RDONLY);
        if (fd < 0) { SETERR(k32_errno(errno)); return NULL; }
        hobj* o = k32_obj_new(H_FILE);
        o->fd = fd;
        o->is_dir = 1;
        o->access = access;
        o->share = 7;
        o->dev = (uint64_t)st.st_dev;
        o->ino = st.st_ino;
        snprintf(o->path, sizeof o->path, "%s", hp);
        SETERR(0);
        return o;
    }
    if (existed && disp == 1) { SETERR(80); return NULL; }
    if (!existed && (disp == 3 || disp == 5)) { SETERR(missing_err(hp)); return NULL; }
    if (disp == 5 && !(acc & 2)) { SETERR(87); return NULL; }
    if (existed && !(st.st_mode & S_IWUSR) && ((acc & 2) || disp == 2 || disp == 5)) { SETERR(5); return NULL; }
    if (((acc & 6) || (access & 4) || disp == 1 || disp == 2 || disp == 5 || !existed || (fa & 0x04000000u)) && !may_write(hp)) return NULL;
    pthread_mutex_lock(&file_m);
    if (existed && share_conflict((uint64_t)st.st_dev, st.st_ino, acc, share & 7)) { pthread_mutex_unlock(&file_m); SETERR(32); return NULL; }
    int fl = (acc & 3) == 3 ? O_RDWR : (acc & 2) ? O_WRONLY : O_RDONLY;
    if ((access & 4) && !(access & 2) && !(access & 0x50000000u)) fl |= O_APPEND;
    if (disp == 1) fl |= O_CREAT | O_EXCL;
    if (disp == 2) fl |= O_CREAT | O_TRUNC;
    if (disp == 4) fl |= O_CREAT;
    if (disp == 5) fl |= O_TRUNC;
    int fd = open(hp, fl, 0644);
    if (fd < 0 && (fl & O_ACCMODE) == O_RDONLY && errno == EACCES) fd = open(hp, O_EVTONLY);
    if (fd < 0) {
        int e = errno;
        pthread_mutex_unlock(&file_m);
        SETERR(e == ENOENT ? missing_err(hp) : e == EEXIST ? 80 : k32_errno(e));
        return NULL;
    }
    if (fstat(fd, &st)) {
        int e = errno;
        close(fd);
        pthread_mutex_unlock(&file_m);
        SETERR(k32_errno(e));
        return NULL;
    }
    hobj* o = k32_obj_new(H_FILE);
    o->fd = fd;
    o->access = access;
    o->share = share & 7;
    o->flags = fa;
    o->dev = (uint64_t)st.st_dev;
    o->ino = st.st_ino;
    o->delete_on_close = (fa & 0x04000000u) != 0;
    o->async = (fa & 0x40000000u) != 0;
    o->append = (fl & O_APPEND) != 0;
    snprintf(o->path, sizeof o->path, "%s", hp);
    o->next_open = open_files;
    open_files = o;
    pthread_mutex_unlock(&file_m);
    if (!existed) {
        uint32_t a = (fa & 0x7fa7 & ~0x80u) | 0x20;
        if (a != 0x20) set_attrs(hp, a);
    } else if (disp == 2 && (fa & 0x7fa7)) set_attrs(hp, (fa & 0x7fa7) | 0x20);
    SETERR(existed && (disp == 2 || disp == 4) ? 183 : 0);
    return o;
}

static uint64_t open_file(const char* path, uint32_t access, uint32_t share, uint32_t disp, uint32_t fa) {
    char full[2048];
    if (!copy_path(path, full)) return INVALID_HANDLE;
    hobj* o = HN_WITHOUT_TURN(open_host(full, access, share, disp, fa));
    return o ? k32_handle_add(o) : INVALID_HANDLE;
}

static int dispose_file(hobj* o) {
    if (o->type == H_FILE) {
        pthread_mutex_lock(&file_m);
        for (hobj** p = &open_files; *p; p = &(*p)->next_open) if (*p == o) { *p = o->next_open; break; }
        pthread_mutex_unlock(&file_m);
        if (o->delete_on_close && o->path[0]) unlink(o->path);
    }
    if (o->type == H_FIND) free(o->data);
    if (o->fd >= 0) close(o->fd);
    o->fd = -1;
    return 0;
}
void k32_file_destroy(hobj* o) {
    (void)HN_WITHOUT_TURN(dispose_file(o));
}

static void h_CreateFileA(y0_ctx* c) { RET(c, open_file((const char*)c->rcx, (uint32_t)c->rdx, (uint32_t)c->r8, (uint32_t)ARG(c, 4), (uint32_t)ARG(c, 5))); }
static void h_CreateFileW(y0_ctx* c) { W2U(c->rcx, b); RET(c, open_file(b, (uint32_t)c->rdx, (uint32_t)c->r8, (uint32_t)ARG(c, 4), (uint32_t)ARG(c, 5))); }

static uint64_t std_h[3] = { 0xfffffffffffffff6ull, 0xfffffffffffffff5ull, 0xfffffffffffffff4ull };
static int fd_of(uint64_t h, hobj** po) {
    if (po) *po = NULL;
    if (h >= 0xfffffffffffffff4ull && h <= 0xfffffffffffffff6ull) return h == 0xfffffffffffffff6ull ? 0 : h == 0xfffffffffffffff5ull ? 1 : 2;
    hobj* o = k32_hget(h);
    if (!o || o->type != H_FILE) return -1;
    if (po) *po = o;
    return o->fd;
}

static pthread_cond_t iocp_cv = PTHREAD_COND_INITIALIZER;
static void post_completion(hobj* o, uint64_t ov, uint32_t bytes) {
    hobj* port = o ? o->port : NULL;
    if (!port || !ov) return;
    uint64_t* pk = calloc(1, 32);
    if (!pk) y0_fatal("no memory for a file completion");
    pk[0] = o->key;
    pk[1] = ov;
    pk[2] = bytes;
    pthread_mutex_lock(&k32_dlk);
    uint64_t** q = (uint64_t**)&port->data;
    while (*q) q = (uint64_t**)&(*q)[3];
    *q = pk;
    pthread_cond_broadcast(&iocp_cv);
    pthread_mutex_unlock(&k32_dlk);
}

static void ov_complete(uint64_t ov, uint64_t done, uint32_t status, int apc) {
    if (!ov) return;
    *(uint64_t*)ov = status;
    *(uint64_t*)(ov + 8) = done;
    uint64_t ev = *(uint64_t*)(ov + 24) & ~1ull;
    if (!ev || apc) return;
    pthread_mutex_lock(&k32_dlk);
    hobj* e = k32_hget(ev);
    if (e && e->type == H_EVENT) { e->signaled = 1; k32_signal(e); }
    pthread_mutex_unlock(&k32_dlk);
}

// files.rs finishes short transfers and returns the actual error separately.
size_t hn_w32_transfer(int fd, void* data, size_t want, int writing, int positioned, off_t off, int* error);

// `apc`: the caller is ReadFileEx, which leaves the event in the OVERLAPPED alone.
static int do_read(uint64_t h, void* buf, uint32_t want, uint32_t* got, uint64_t ov, int apc) {
    hobj* o;
    int fd = fd_of(h, &o);
    if (got) *got = 0;
    if (fd < 0) { SETERR(6); return 0; }
    if (o && !(want_access(o->access) & 1) && o->type == H_FILE) { SETERR(5); return 0; }
    if (!buf && want) { SETERR(87); return 0; }
    off_t off = ov ? (off_t)*(uint64_t*)(ov + 16) : 0;
    int error = 0;
    k32_hold(o);
    size_t done = HN_WITHOUT_TURN(hn_w32_transfer(fd, buf, want, 0, ov != 0, off, &error));
    if (!error && ov && o && !o->async) lseek(fd, off + (off_t)done, SEEK_SET);
    int eof = ov && !done && want && !error;
    if (got) *got = (uint32_t)done;
    ov_complete(ov, done, error ? 0xC0000185u : eof ? 0xC0000011u : 0, apc);
    if (ov && !apc && !error && !eof) post_completion(o, ov, (uint32_t)done);
    k32_release(o);
    if (error || eof) { SETERR(eof ? 38 : k32_errno(error)); return 0; }
    return 1;
}

static int do_write(uint64_t h, const void* buf, uint32_t n, uint32_t* put, uint64_t ov) {
    hobj* o;
    int fd = fd_of(h, &o);
    if (put) *put = 0;
    if (fd < 0) { SETERR(6); return 0; }
    if (!buf && n) { SETERR(87); return 0; }
    if (o && !(want_access(o->access) & 2) && !(o->access & 4)) { SETERR(5); return 0; }
    int positioned = ov && o && !o->append;
    off_t off = positioned ? (off_t)*(uint64_t*)(ov + 16) : 0;
    if (positioned && off == -1) {
        if (lseek(fd, 0, SEEK_END) < 0) { SETERR(k32_errno(errno)); return 0; }
        positioned = 0;
    }
    int error = 0;
    k32_hold(o);
    size_t done = HN_WITHOUT_TURN(hn_w32_transfer(fd, (void*)buf, n, 1, positioned, off, &error));
    if (!error && positioned && !o->async) lseek(fd, off + (off_t)done, SEEK_SET);
    if (put) *put = (uint32_t)done;
    ov_complete(ov, done, error ? 0xC0000185u : 0, 0);
    if (ov && !error) post_completion(o, ov, (uint32_t)done);
    k32_release(o);
    if (error) { SETERR(k32_errno(error)); return 0; }
    return 1;
}

static void h_ReadFile(y0_ctx* c) { RET(c, do_read(c->rcx, (void*)c->rdx, (uint32_t)c->r8, (uint32_t*)c->r9, ARG(c, 4), 0)); }
static void h_WriteFile(y0_ctx* c) { RET(c, do_write(c->rcx, (const void*)c->rdx, (uint32_t)c->r8, (uint32_t*)c->r9, ARG(c, 4))); }
static void h_ReadFileEx(y0_ctx* c) {
    uint32_t got = 0;
    int ok = do_read(c->rcx, (void*)c->rdx, (uint32_t)c->r8, &got, c->r9, 1);
    if (ok) k32_queue_apc(k32_self(), ARG(c, 4), 0, got, c->r9);
    RET(c, ok);
}
static void h_CreateIoCompletionPort(y0_ctx* c) {
    uint64_t fh = c->rcx, port = c->rdx;
    // The handle and the file each own one reference. Validate before allocating.
    pthread_mutex_lock(&k32_dlk);
    hobj* f = fh == INVALID_HANDLE ? NULL : k32_hget_type(fh, H_FILE);
    hobj* p = port ? k32_hget_type(port, H_IOCP) : NULL;
    if ((fh != INVALID_HANDLE && !f) || (port && !p) || (f && f->port)) {
        pthread_mutex_unlock(&k32_dlk);
        SETERR(fh != INVALID_HANDLE && !f ? 6 : 87);
        RET(c, 0);
        return;
    }
    if (!p) p = k32_obj_new(H_IOCP);
    if (f) { p->refs++; f->port = p; f->key = c->r8; }
    pthread_mutex_unlock(&k32_dlk);
    RET(c, port ? port : k32_handle_add(p));
}
// The game's clock for the limits of waits: it stands still while a loaded match waits to be played (time.rs).
uint64_t k32_uptime_ns(void);
static int iocp_pop(hobj* p, uint32_t ms, uint64_t* out) {
    pthread_mutex_lock(&k32_dlk);
    struct timespec rel = { ms / 1000, (long)(ms % 1000) * 1000000 };
    uint64_t start = k32_uptime_ns();
    while (!p->data) {
        if (ms == 0) { pthread_mutex_unlock(&k32_dlk); return 0; }
        if (ms == 0xffffffffu) k32_sleep(&iocp_cv, &k32_dlk, NULL);
        else {
            uint64_t el = k32_uptime_ns() - start;
            if (el >= (uint64_t)ms * 1000000ull) { pthread_mutex_unlock(&k32_dlk); return 0; }
            uint64_t left = (uint64_t)ms * 1000000ull - el;
            rel.tv_sec = (time_t)(left / 1000000000ull);
            rel.tv_nsec = (long)(left % 1000000000ull);
            k32_sleep(&iocp_cv, &k32_dlk, &rel);
        }
    }
    uint64_t* pk = p->data;
    p->data = (void*)pk[3];
    pthread_mutex_unlock(&k32_dlk);
    memcpy(out, pk, 24);
    free(pk);
    return 1;
}
static void h_GetQueuedCompletionStatus(y0_ctx* c) {
    if (!c->rdx || !c->r8 || !c->r9) { SETERR(87); RET(c, 0); return; }
    hobj* p = k32_hget_type(c->rcx, H_IOCP);
    if (!p) { SETERR(6); RET(c, 0); return; }
    uint64_t pk[3];
    k32_hold(p);
    int some = iocp_pop(p, (uint32_t)ARG(c, 4), pk);
    k32_release(p);
    if (!some) { *(uint64_t*)c->r9 = 0; SETERR(258); RET(c, 0); return; }
    *(uint32_t*)c->rdx = (uint32_t)pk[2];
    *(uint64_t*)c->r8 = pk[0];
    *(uint64_t*)c->r9 = pk[1];
    RET(c, 1);
}

// Keep the descriptor alive even if the game closes its last handle during I/O.
static int file_stat(uint64_t handle, struct stat* st, char* path) {
    hobj* o;
    int fd = fd_of(handle, &o);
    if (fd < 0) { SETERR(6); return 0; }
    if (path) snprintf(path, 1024, "%s", o ? o->path : "");
    k32_hold(o);
    int rc = HN_WITHOUT_TURN(fstat(fd, st));
    int error = errno;
    k32_release(o);
    if (rc) SETERR(k32_errno(error));
    return rc == 0;
}
static void h_GetFileSizeEx(y0_ctx* c) {
    if (!c->rdx) { SETERR(87); RET(c, 0); return; }
    struct stat st;
    if (!file_stat(c->rcx, &st, NULL)) { RET(c, 0); return; }
    *(int64_t*)c->rdx = st.st_size;
    RET(c, 1);
}
static void h_SetFilePointer(y0_ctx* c) {
    int fd = fd_of(c->rcx, NULL);
    if (fd < 0) { SETERR(6); RET(c, 0xffffffffu); return; }
    int64_t off = (int32_t)c->rdx;
    if (c->r8) off = (int64_t)((uint64_t)*(uint32_t*)c->r8 << 32 | (uint32_t)c->rdx);
    if ((uint32_t)c->r9 > 2) { SETERR(87); RET(c, 0xffffffffu); return; }
    off_t r = lseek(fd, off, (int)c->r9);
    if (r < 0) { SETERR(131); RET(c, 0xffffffffu); return; }
    if (c->r8) *(int32_t*)c->r8 = (int32_t)(r >> 32);
    SETERR(0);
    RET(c, (uint32_t)r);
}
static void h_SetFilePointerEx(y0_ctx* c) {
    int fd = fd_of(c->rcx, NULL);
    if (fd < 0) { SETERR(6); RET(c, 0); return; }
    if ((uint32_t)c->r9 > 2) { SETERR(87); RET(c, 0); return; }
    off_t r = lseek(fd, (off_t)c->rdx, (int)c->r9);
    if (r < 0) { SETERR(131); RET(c, 0); return; }
    if (c->r8) *(int64_t*)c->r8 = r;
    RET(c, 1);
}
static void finish_file(y0_ctx* c, int truncate) {
    hobj* o;
    int fd = fd_of(c->rcx, &o);
    if (fd < 0) { SETERR(6); RET(c, 0); return; }
    k32_hold(o);
    int rc = HN_WITHOUT_TURN(truncate ? ftruncate(fd, lseek(fd, 0, SEEK_CUR)) : fsync(fd));
    int error = errno;
    k32_release(o);
    if (rc) SETERR(k32_errno(error));
    RET(c, !rc);
}
static void h_SetEndOfFile(y0_ctx* c) { finish_file(c, 1); }
static void h_FlushFileBuffers(y0_ctx* c) { finish_file(c, 0); }
static void h_GetFileType(y0_ctx* c) {
    struct stat st;
    if (!file_stat(c->rcx, &st, NULL)) { RET(c, 0); return; }
    SETERR(0);
    RET(c, S_ISCHR(st.st_mode) ? 2 : (S_ISFIFO(st.st_mode) || S_ISSOCK(st.st_mode)) ? 3 : 1);
}

static void fill_times(const struct stat* st, uint8_t* p) {
    uint64_t cr = ts_to_ft(st->st_birthtimespec), ac = ts_to_ft(st->st_atimespec), wr = ts_to_ft(st->st_mtimespec);
    memcpy(p, &cr, 8);
    memcpy(p + 8, &ac, 8);
    memcpy(p + 16, &wr, 8);
}
static void fill_attr_data(const char* hp, const struct stat* st, uint8_t* out) {
    uint32_t a = HN_WITHOUT_TURN(attrs_of(hp, st));
    memcpy(out, &a, 4);
    fill_times(st, out + 4);
    uint32_t hi = S_ISDIR(st->st_mode) ? 0 : (uint32_t)((uint64_t)st->st_size >> 32), lo = S_ISDIR(st->st_mode) ? 0 : (uint32_t)st->st_size;
    memcpy(out + 28, &hi, 4);
    memcpy(out + 32, &lo, 4);
}

static void h_GetFileInformationByHandle(y0_ctx* c) {
    if (!c->rdx) { SETERR(87); RET(c, 0); return; }
    char path[1024];
    struct stat st;
    if (!file_stat(c->rcx, &st, path)) { RET(c, 0); return; }
    uint8_t* p = (uint8_t*)c->rdx;
    memset(p, 0, 52);
    fill_attr_data(path, &st, p);
    uint32_t links = (uint32_t)st.st_nlink, serial = (uint32_t)st.st_dev, idhi = (uint32_t)(st.st_ino >> 32), idlo = (uint32_t)st.st_ino;
    memmove(p + 32, p + 28, 8);
    memcpy(p + 28, &serial, 4);
    memcpy(p + 40, &links, 4);
    memcpy(p + 44, &idhi, 4);
    memcpy(p + 48, &idlo, 4);
    RET(c, 1);
}

static uint32_t file_attrs_host(const char* hp) {
    struct stat st;
    if (stat(hp, &st)) { SETERR(errno == ENOENT ? missing_err(hp) : k32_errno(errno)); return 0xffffffffu; }
    return attrs_of(hp, &st);
}
static uint32_t file_attrs(const char* path) {
    char hp[1024];
    if (!to_host(path, hp)) return 0xffffffffu;
    return HN_WITHOUT_TURN(file_attrs_host(hp));
}
static void h_GetFileAttributesA(y0_ctx* c) { RET(c, file_attrs((const char*)c->rcx)); }
static int attr_ex(const char* path, uint8_t* out) {
    if (!out) { SETERR(87); return 0; }
    char hp[1024];
    if (!to_host(path, hp)) return 0;
    struct stat st;
    if (HN_WITHOUT_TURN(stat(hp, &st))) { SETERR(errno == ENOENT ? HN_WITHOUT_TURN(missing_err(hp)) : k32_errno(errno)); return 0; }
    memset(out, 0, 36);
    fill_attr_data(hp, &st, out);
    return 1;
}
static void h_GetFileAttributesExA(y0_ctx* c) { RET(c, attr_ex((const char*)c->rcx, (uint8_t*)c->r8)); }
static int set_attr_path_host(const char* hp, uint32_t a) {
    struct stat st;
    if (stat(hp, &st)) { SETERR(errno == ENOENT ? missing_err(hp) : k32_errno(errno)); return 0; }
    return may_write(hp) && set_attrs(hp, a);
}
static int set_attr_path(const char* path, uint32_t a) {
    char hp[1024];
    if (!to_host(path, hp)) return 0;
    return HN_WITHOUT_TURN(set_attr_path_host(hp, a));
}
static void h_SetFileAttributesA(y0_ctx* c) { RET(c, set_attr_path((const char*)c->rcx, (uint32_t)c->rdx)); }

static int do_mkdir_host(const char* hp) {
    struct stat st;
    if (!stat(hp, &st)) { SETERR(183); return 0; }
    if (!may_write(hp)) return 0;
    if (mkdir(hp, 0755)) { SETERR(errno == ENOENT ? 3 : k32_errno(errno)); return 0; }
    return 1;
}
static int do_mkdir(const char* path) {
    char hp[1024];
    if (!to_host(path, hp)) return 0;
    return HN_WITHOUT_TURN(do_mkdir_host(hp));
}
static void h_CreateDirectoryA(y0_ctx* c) { RET(c, do_mkdir((const char*)c->rcx)); }
static int do_rmdir_host(const char* hp) {
    struct stat st;
    if (stat(hp, &st)) { SETERR(errno == ENOENT ? missing_err(hp) : k32_errno(errno)); return 0; }
    if (!S_ISDIR(st.st_mode)) { SETERR(267); return 0; }
    if (!may_write(hp)) return 0;
    if (rmdir(hp)) { SETERR(errno == ENOENT ? missing_err(hp) : k32_errno(errno)); return 0; }
    return 1;
}
static int do_rmdir(const char* path) {
    char hp[1024];
    if (!to_host(path, hp)) return 0;
    return HN_WITHOUT_TURN(do_rmdir_host(hp));
}
static void h_RemoveDirectoryA(y0_ctx* c) { RET(c, do_rmdir((const char*)c->rcx)); }
static int do_unlink_host(const char* hp) {
    struct stat st;
    if (stat(hp, &st)) { SETERR(errno == ENOENT ? missing_err(hp) : k32_errno(errno)); return 0; }
    if (S_ISDIR(st.st_mode) || !(st.st_mode & S_IWUSR)) { SETERR(5); return 0; }
    if (!may_write(hp)) return 0;
    pthread_mutex_lock(&file_m);
    int busy = open_without_share((uint64_t)st.st_dev, st.st_ino, 4);
    pthread_mutex_unlock(&file_m);
    if (busy) { SETERR(32); return 0; }
    if (unlink(hp)) { SETERR(k32_errno(errno)); return 0; }
    return 1;
}
static int do_unlink(const char* path) {
    char hp[1024];
    if (!to_host(path, hp)) return 0;
    return HN_WITHOUT_TURN(do_unlink_host(hp));
}
static void h_DeleteFileA(y0_ctx* c) { RET(c, do_unlink((const char*)c->rcx)); }

static int move_file_host(const char* a, const char* b, int replace) {
    struct stat st, dst;
    if (stat(a, &st)) { SETERR(errno == ENOENT ? missing_err(a) : k32_errno(errno)); return 0; }
    int exists = stat(b, &dst) == 0;
    int same = exists && dst.st_ino == st.st_ino && dst.st_dev == st.st_dev;
    if (exists && !same) {
        if (!replace) { SETERR(183); return 0; }
        if (S_ISDIR(dst.st_mode) || !(dst.st_mode & S_IWUSR)) { SETERR(5); return 0; }
    }
    if (!may_write(a) || !may_write(b)) return 0;
    pthread_mutex_lock(&file_m);
    int busy = open_without_share((uint64_t)st.st_dev, st.st_ino, 4);
    if (!busy && exists && !same) busy = open_without_share((uint64_t)dst.st_dev, dst.st_ino, 4);
    pthread_mutex_unlock(&file_m);
    if (busy) { SETERR(32); return 0; }
    // Another thread may have made the target since we looked: macOS looks again and renames in one step. A disk that cannot
    // do that (ENOTSUP) gets the ordinary way.
    int failed = replace || same ? -1 : renamex_np(a, b, RENAME_EXCL);
    if (failed && (replace || same || errno == ENOTSUP)) failed = rename(a, b);
    if (failed) {
        SETERR(errno == ENOENT ? missing_err(b) : k32_errno(errno));
        return 0;
    }
    return 1;
}
static int move_file(const char* from, const char* to, int replace) {
    char a[2048], b[2048], src[1024], dst[1024];
    if (!copy_path(from, a) || !copy_path(to, b)) return 0;
    return HN_WITHOUT_TURN(resolve_host(a, src) && resolve_host(b, dst) && move_file_host(src, dst, replace));
}
static void h_MoveFileA(y0_ctx* c) { RET(c, move_file((const char*)c->rcx, (const char*)c->rdx, 0)); }
static void h_MoveFileExA(y0_ctx* c) {
    const uint32_t allowed = 1u | 2u | 8u; // REPLACE_EXISTING | COPY_ALLOWED | WRITE_THROUGH
    uint32_t flags = (uint32_t)c->r8;
    if ((flags & ~allowed) != 0 || !c->rdx) {
        y0_fatal("KERNEL32.dll!MoveFileExA with flags 0x%x", flags);
    }
    RET(c, move_file((const char*)c->rcx, (const char*)c->rdx, (flags & 1u) != 0));
}

typedef struct { char name[256]; struct stat st; uint32_t attrs; } fentry;
static int upcase_cmp(const void* x, const void* y) {
    const char* a = ((const fentry*)x)->name;
    const char* b = ((const fentry*)y)->name;
    uint16_t wa[256], wb[256];
    size_t na = k32_u2w(a, wa, 256), nb = k32_u2w(b, wb, 256);
    for (size_t i = 0; i < na && i < nb; i++) {
        uint16_t ca = wa[i], cb = wb[i];
        if (ca >= 'a' && ca <= 'z') ca -= 32;
        if (cb >= 'a' && cb <= 'z') cb -= 32;
        if (ca >= 0xe0 && ca <= 0xfe && ca != 0xf7) ca -= 32;
        if (cb >= 0xe0 && cb <= 0xfe && cb != 0xf7) cb -= 32;
        if (ca != cb) return ca < cb ? -1 : 1;
    }
    return na < nb ? -1 : na > nb;
}

static int wild_match(const char* p, const char* s) {
    if (!strcmp(p, "*") || !strcmp(p, "*.*")) return 1;
    while (*p) {
        if (*p == '*') {
            p++;
            if (!*p) return 1;
            for (const char* t = s; ; t++) { if (wild_match(p, t)) return 1; if (!*t) return 0; }
        }
        if (*p == '?') { if (!*s) { p++; continue; } p++; s++; continue; }
        if (*p == '.' && !*s && (!p[1] || !strcmp(p + 1, "*"))) return 1;
        uint8_t a = (uint8_t)*p, b = (uint8_t)*s;
        if (a < 0x80 && b < 0x80 ? (a | (a >= 'A' && a <= 'Z' ? 32 : 0)) != (b | (b >= 'A' && b <= 'Z' ? 32 : 0)) : a != b) return 0;
        p++;
        s++;
    }
    return !*s;
}

static hobj* scan_directory(const char* hp, const char* pat, int is_root, int wide) {
    struct stat dst;
    if (stat(hp, &dst) || !S_ISDIR(dst.st_mode)) { SETERR(3); return NULL; }
    if (!pat[0]) { SETERR(2); return NULL; }
    DIR* d = opendir(hp);
    if (!d) { SETERR(3); return NULL; }
    int cap = 64, n = 0;
    fentry* ents = malloc(sizeof *ents * (size_t)cap);
    if (!ents) { closedir(d); SETERR(8); return NULL; }
    struct dirent* e;
    while ((e = readdir(d))) {
        if (is_root && (!strcmp(e->d_name, ".") || !strcmp(e->d_name, ".."))) continue;
        if (!strcmp(e->d_name, ".DS_Store")) continue;
        if (!wild_match(pat, e->d_name)) continue;
        if (n == cap) {
            fentry* more = cap <= INT_MAX / 2 ? realloc(ents, sizeof *ents * (size_t)cap * 2) : NULL;
            if (!more) { free(ents); closedir(d); SETERR(8); return NULL; }
            ents = more;
            cap *= 2;
        }
        char fp[2048];
        snprintf(fp, sizeof fp, "%s/%s", hp, e->d_name);
        if (stat(fp, &ents[n].st)) continue;
        snprintf(ents[n].name, sizeof ents[n].name, "%s", e->d_name);
        ents[n].attrs = attrs_of(fp, &ents[n].st);
        n++;
    }
    closedir(d);
    if (!n) { free(ents); SETERR(2); return NULL; }
    qsort(ents, (size_t)n, sizeof *ents, upcase_cmp);
    hobj* o = k32_obj_new(H_FIND);
    o->data = ents;
    o->dir_count = n;
    o->dir_pos = 0;
    o->wide = wide;
    return o;
}
static uint64_t find_first(const char* path, uint8_t* out, int wide) {
    if (!path || !out) { SETERR(87); return INVALID_HANDLE; }
    char full[2048];
    full_path(path, full, sizeof full, NULL);
    char* bs = strrchr(full, '\\');
    char pat[256];
    snprintf(pat, sizeof pat, "%s", bs ? bs + 1 : full);
    if (bs) bs[1] = 0;
    char hp[1024];
    if (!to_host(full, hp)) return INVALID_HANDLE;
    int is_root = strlen(full) <= 3;
    hobj* o = HN_WITHOUT_TURN(scan_directory(hp, pat, is_root, wide));
    return o ? k32_handle_add(o) : INVALID_HANDLE;
}
static int find_emit(hobj* o, uint8_t* out) {
    if (o->dir_pos >= o->dir_count) { SETERR(18); return 0; }
    fentry* f = &((fentry*)o->data)[o->dir_pos++];
    memset(out, 0, o->wide ? 592 : 320);
    memcpy(out, &f->attrs, 4);
    fill_times(&f->st, out + 4);
    uint32_t hi = S_ISDIR(f->st.st_mode) ? 0 : (uint32_t)((uint64_t)f->st.st_size >> 32), lo = S_ISDIR(f->st.st_mode) ? 0 : (uint32_t)f->st.st_size;
    memcpy(out + 28, &hi, 4);
    memcpy(out + 32, &lo, 4);
    if (o->wide) k32_u2w(f->name, (uint16_t*)(out + 44), 260);
    else {
        // As CreateFileA and the others take it: UTF-8.
        _Static_assert(sizeof f->name <= 260, "it fits, with its zero");
        memcpy(out + 44, f->name, strlen(f->name));
    }
    return 1;
}
static void find_start(y0_ctx* c, const char* path, int wide, uint8_t* out) {
    uint64_t h = find_first(path, out, wide);
    if (h == INVALID_HANDLE) { RET(c, h); return; }
    find_emit(k32_hget(h), out);
    RET(c, h);
}
static void h_FindFirstFileA(y0_ctx* c) { find_start(c, (const char*)c->rcx, 0, (uint8_t*)c->rdx); }
static void h_FindFirstFileW(y0_ctx* c) { W2U(c->rcx, b); find_start(c, b, 1, (uint8_t*)c->rdx); }
static void h_FindNextFileA(y0_ctx* c) {
    if (!c->rdx) { SETERR(87); RET(c, 0); return; }
    hobj* o = k32_hget_type(c->rcx, H_FIND);
    if (!o) { SETERR(6); RET(c, 0); return; }
    RET(c, find_emit(o, (uint8_t*)c->rdx));
}
static void h_FindNextFileW(y0_ctx* c) { h_FindNextFileA(c); }
static void h_FindClose(y0_ctx* c) {
    if (!k32_hget_type(c->rcx, H_FIND)) { SETERR(6); RET(c, 0); return; }
    RET(c, k32_close(c->rcx));
}

static void h_GetCurrentDirectoryA(y0_ctx* c) {
    if ((uint32_t)c->rcx && !c->rdx) { SETERR(87); RET(c, 0); return; }
    size_t n = strlen(cwd_win);
    if (n + 1 > (uint32_t)c->rcx) { RET(c, n + 1); return; }
    memcpy((char*)c->rdx, cwd_win, n + 1);
    RET(c, n);
}

static void h_GetStdHandle(y0_ctx* c) {
    uint32_t w = (uint32_t)c->rcx;
    RET(c, w == 0xfffffff6u ? std_h[0] : w == 0xfffffff5u ? std_h[1] : w == 0xfffffff4u ? std_h[2] : INVALID_HANDLE);
}

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(CreateFileA)
HN_EXPORT(CreateFileW)
HN_EXPORT(ReadFile)
HN_EXPORT(WriteFile)
HN_EXPORT(ReadFileEx)
HN_EXPORT(CreateIoCompletionPort)
HN_EXPORT(GetQueuedCompletionStatus)
HN_EXPORT(GetFileSizeEx)
HN_EXPORT(SetFilePointer)
HN_EXPORT(SetFilePointerEx)
HN_EXPORT(SetEndOfFile)
HN_EXPORT(FlushFileBuffers)
HN_EXPORT(GetFileType)
HN_EXPORT(GetFileInformationByHandle)
HN_EXPORT(GetFileAttributesA)
HN_EXPORT(GetFileAttributesExA)
HN_EXPORT(SetFileAttributesA)
HN_EXPORT(CreateDirectoryA)
HN_EXPORT(RemoveDirectoryA)
HN_EXPORT(DeleteFileA)
HN_EXPORT(MoveFileA)
HN_EXPORT(MoveFileExA)
HN_EXPORT(FindFirstFileA)
HN_EXPORT(FindFirstFileW)
HN_EXPORT(FindNextFileA)
HN_EXPORT(FindNextFileW)
HN_EXPORT(FindClose)
HN_EXPORT(GetCurrentDirectoryA)
HN_EXPORT(GetStdHandle)
