// From decanter's host/k32_obj.c (MIT, see LICENSE and README.md), cut down to what the game imports.
#include "k32.h"
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>

pthread_mutex_t k32_dlk = PTHREAD_MUTEX_INITIALIZER;
__thread uint32_t k32_last_error;
uint32_t* h_last_error_place(void) { return &k32_last_error; } // for Rust

// Threads, by hn-win32's Rust (lib.rs), which hands them to the TurnScheduler. `start` comes back in k32_thread_run.
uint32_t hn_w32_spawn(k32_thread* t, uint64_t stack, int whole, int priority, int suspended);
uint32_t hn_w32_turn_id(void);
int hn_w32_resume(uint32_t turn_id);
// The scheduler may forget the thread once it has ended: nobody has a handle any more.
void hn_w32_forget(uint32_t turn_id);
// Ends the running thread, whichever fiber it is on.
_Noreturn void hn_w32_exit_thread(uint32_t code);
void hn_w32_set_priority(uint32_t turn_id, int priority);
// Tells every started image that a thread begins (2) or ends (3), as Windows does.
void hn_w32_tell_images(y0_ctx* c, uint32_t reason);
// Calls f with the thread environment block of every thread.
void hn_w32_each_environment(void (*f)(uint64_t block, uint32_t slot), uint32_t slot);

void k32_sleep(pthread_cond_t* cv, pthread_mutex_t* m, const struct timespec* rel) {
    hn_turn_leave();
    if (rel) pthread_cond_timedwait_relative_np(cv, m, rel);
    else pthread_cond_wait(cv, m);
    pthread_mutex_unlock(m);
    hn_turn_enter();
    pthread_mutex_lock(m);
}

#define HMAX 65536
static hobj* handles[HMAX];
static hobj* named;

static hobj* obj_new(int type) {
    hobj* o = calloc(1, sizeof *o);
    if (!o) y0_fatal("no memory for a Windows object");
    o->type = type;
    o->fd = -1;
    o->refs = 1;
    return o;
}

hobj* k32_obj_new(int type) { return obj_new(type); }

uint64_t k32_handle_add(hobj* o) {
    pthread_mutex_lock(&k32_dlk);
    for (int i = 1; i < HMAX; i++)
        if (!handles[i]) {
            handles[i] = o;
            pthread_mutex_unlock(&k32_dlk);
            return (uint64_t)i * 4;
        }
    pthread_mutex_unlock(&k32_dlk);
    y0_fatal("handle table full");
}

hobj* k32_hget(uint64_t h) {
    if (h & 3 || h / 4 >= HMAX || !h) return NULL;
    return handles[h / 4];
}

hobj* k32_hget_type(uint64_t h, int type) {
    hobj* o = k32_hget(h);
    return o && o->type == type ? o : NULL;
}

static void obj_release(hobj* o) {
    if (--o->refs > 0) return;
    if (o->name[0]) {
        for (hobj** p = &named; *p; p = &(*p)->next_obj)
            if (*p == o) { *p = o->next_obj; break; }
    }
    if (o->type == H_IOCP) {
        for (uint64_t* pk = o->data; pk;) { uint64_t* next = (uint64_t*)pk[3]; free(pk); pk = next; }
    }
    if (o->type == H_FILE || o->type == H_FIND) {
        if (o->port) obj_release(o->port);
        pthread_mutex_unlock(&k32_dlk);
        k32_file_destroy(o);
        pthread_mutex_lock(&k32_dlk);
    }
    if (o->thr && o->thr->start && o->thr->turn_id) hn_w32_forget(o->thr->turn_id);
    if (o->thr) pthread_cond_destroy(&o->thr->cv);
    free(o->thr);
    free(o);
}
void k32_hold(hobj* o) {
    if (!o) return;
    pthread_mutex_lock(&k32_dlk);
    o->refs++;
    pthread_mutex_unlock(&k32_dlk);
}
void k32_release(hobj* o) {
    if (!o) return;
    pthread_mutex_lock(&k32_dlk);
    obj_release(o);
    pthread_mutex_unlock(&k32_dlk);
}

int k32_close(uint64_t h) {
    if (h == (uint64_t)-1 || h == (uint64_t)-2) return 1;
    pthread_mutex_lock(&k32_dlk);
    hobj* o = k32_hget(h);
    if (!o) { pthread_mutex_unlock(&k32_dlk); SETERR(6); return 0; }
    handles[h / 4] = NULL;
    obj_release(o);
    pthread_mutex_unlock(&k32_dlk);
    return 1;
}
static void h_CloseHandle(y0_ctx* c) { RET(c, k32_close(c->rcx)); }

static hobj* process;
static void init_process(void) {
    process = obj_new(H_PROCESS);
    process->refs = 1 << 30;
}
static hobj* process_obj(void) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, init_process);
    return process;
}

static __thread k32_thread* me;
static uint32_t next_tid = 0x1000;

static k32_thread* thread_new(void) {
    k32_thread* t = calloc(1, sizeof *t);
    if (!t) y0_fatal("no memory for a Windows thread");
    pthread_cond_init(&t->cv, NULL);
    t->obj = obj_new(H_THREAD);
    t->obj->thr = t;
    t->obj->exit_code = 259;
    pthread_mutex_lock(&k32_dlk);
    t->tid = next_tid;
    next_tid += 4;
    pthread_mutex_unlock(&k32_dlk);
    return t;
}
static void set_block_tid(const y0_ctx* c, uint32_t tid) { if (c && c->gs_base) *(uint64_t*)(c->gs_base + 0x48) = tid; }

k32_thread* k32_self(void) {
    if (!me) {
        me = thread_new();
        me->turn_id = hn_w32_turn_id();
        set_block_tid(y0_tls_ctx, me->tid);
    }
    return me;
}
// For fibers.rs: fiber-local storage moves with the fiber.
k32_local* k32_fls(void) { return k32_self()->fls; }

static hobj* resolve(uint64_t h) {
    if (h == (uint64_t)-2) return k32_self()->obj;
    if (h == (uint64_t)-1) return process_obj();
    return k32_hget(h);
}

void k32_signal(hobj* o) {
    for (k32_wnode* w = o->waiters; w; w = w->next) pthread_cond_signal(&w->t->cv);
}

static int satisfied(hobj* o, k32_thread* t) {
    switch (o->type) {
    case H_EVENT: case H_THREAD: return o->signaled;
    case H_SEM: return o->count > 0;
    case H_MUTEX: return !o->owner || o->owner == t;
    case H_PROCESS: return 0;
    default: return 1;
    }
}

static int acquire(hobj* o, k32_thread* t) {
    switch (o->type) {
    case H_EVENT: if (!o->manual) o->signaled = 0; break;
    case H_SEM: o->count--; break;
    case H_MUTEX:
        if (o->owner == t) o->recursion++;
        else {
            o->owner = t;
            o->recursion = 1;
            o->refs++;
            if (t->nowned == 64) y0_fatal("a thread owns more than 64 mutexes");
            t->owned[t->nowned++] = o;
        }
        if (o->abandoned) { o->abandoned = 0; return 1; }
        break;
    }
    return 0;
}

// The clock that stands still while the Mac sleeps: on Windows too a limit does not count that time.
// It also stands still while a match that was loaded ahead waits to be played (time.rs).
uint64_t k32_uptime_ns(void);
static void uptime(struct timespec* ts) {
    uint64_t ns = k32_uptime_ns();
    ts->tv_sec = (time_t)(ns / 1000000000);
    ts->tv_nsec = (long)(ns % 1000000000);
}
static void abs_deadline(struct timespec* ts, uint32_t ms) {
    uptime(ts);
    ts->tv_sec += ms / 1000;
    ts->tv_nsec += (long)(ms % 1000) * 1000000;
    if (ts->tv_nsec >= 1000000000) { ts->tv_sec++; ts->tv_nsec -= 1000000000; }
}

static int remaining(const struct timespec* dl, struct timespec* rel) {
    struct timespec now;
    uptime(&now);
    rel->tv_sec = dl->tv_sec - now.tv_sec;
    rel->tv_nsec = dl->tv_nsec - now.tv_nsec;
    if (rel->tv_nsec < 0) { rel->tv_sec--; rel->tv_nsec += 1000000000; }
    return rel->tv_sec > 0 || (rel->tv_sec == 0 && rel->tv_nsec > 0);
}

void k32_queue_apc(k32_thread* t, uint64_t fn, uint64_t a, uint64_t b, uint64_t c) {
    k32_apc* ap = calloc(1, sizeof *ap);
    if (!ap) y0_fatal("no memory for an APC");
    ap->fn = fn; ap->arg = a; ap->arg2 = b; ap->arg3 = c;
    pthread_mutex_lock(&k32_dlk);
    k32_apc** q = &t->apcs;
    while (*q) q = &(*q)->next;
    *q = ap;
    pthread_cond_signal(&t->cv);
    pthread_mutex_unlock(&k32_dlk);
}
static void k32_run_apcs(void) {
    k32_thread* t = k32_self();
    for (;;) {
        pthread_mutex_lock(&k32_dlk);
        k32_apc* a = t->apcs;
        if (a) t->apcs = a->next;
        pthread_mutex_unlock(&k32_dlk);
        if (!a) return;
        uint64_t args[3] = { a->arg, a->arg2, a->arg3 };
        y0_guest_call(y0_tls_ctx, a->fn, 3, args);
        free(a);
    }
}

static uint32_t k32_wait(int n, const uint64_t* hs, int all, uint32_t ms, int alertable) {
    k32_thread* t = k32_self();
    if (n < 0 || n > 64) { SETERR(87); return 0xffffffffu; }
    hobj* objs[64];
    pthread_mutex_lock(&k32_dlk);
    for (int i = 0; i < n; i++) {
        objs[i] = resolve(hs[i]);
        if (!objs[i]) { pthread_mutex_unlock(&k32_dlk); SETERR(6); return 0xffffffffu; }
    }
    // Another thread may close a handle while this one waits.
    for (int i = 0; i < n; i++) objs[i]->refs++;
#define DONE(result) do { uint32_t r_ = (result); for (int i_ = 0; i_ < n; i_++) obj_release(objs[i_]); pthread_mutex_unlock(&k32_dlk); return r_; } while (0)
    struct timespec dl;
    if (ms != 0xffffffffu) abs_deadline(&dl, ms);
    k32_wnode nodes[64];
    for (;;) {
        if (alertable && t->apcs) {
            pthread_mutex_unlock(&k32_dlk);
            k32_run_apcs();
            pthread_mutex_lock(&k32_dlk);
            DONE(0xc0);
        }
        if (n) {
            if (all) {
                int ok = 1;
                for (int i = 0; i < n && ok; i++) ok = satisfied(objs[i], t);
                if (ok) {
                    int ab = -1;
                    for (int i = 0; i < n; i++) if (acquire(objs[i], t) && ab < 0) ab = i;
                    DONE(ab >= 0 ? 0x80u + (uint32_t)ab : 0);
                }
            } else {
                for (int i = 0; i < n; i++)
                    if (satisfied(objs[i], t)) {
                        int ab = acquire(objs[i], t);
                        DONE((ab ? 0x80u : 0) + (uint32_t)i);
                    }
            }
        }
        struct timespec rel;
        if (ms != 0xffffffffu && !remaining(&dl, &rel)) DONE(n ? 0x102 : 0);
        for (int i = 0; i < n; i++) { nodes[i].t = t; nodes[i].next = objs[i]->waiters; objs[i]->waiters = &nodes[i]; }
        // As k32_sleep, but off the waiting lists first: those are only right under the lock.
        hn_turn_leave();
        if (ms == 0xffffffffu) pthread_cond_wait(&t->cv, &k32_dlk);
        else pthread_cond_timedwait_relative_np(&t->cv, &k32_dlk, &rel);
        for (int i = 0; i < n; i++)
            for (k32_wnode** p = &objs[i]->waiters; *p; p = &(*p)->next)
                if (*p == &nodes[i]) { *p = nodes[i].next; break; }
        pthread_mutex_unlock(&k32_dlk);
        hn_turn_enter();
        pthread_mutex_lock(&k32_dlk);
    }
#undef DONE
}

static void h_WaitForSingleObject(y0_ctx* c) { RET(c, k32_wait(1, &c->rcx, 0, (uint32_t)c->rdx, 0)); }
static void h_WaitForSingleObjectEx(y0_ctx* c) { RET(c, k32_wait(1, &c->rcx, 0, (uint32_t)c->rdx, (int)(uint32_t)c->r8)); }
static void h_WaitForMultipleObjects(y0_ctx* c) {
    if (!(uint32_t)c->rcx || !c->rdx) { SETERR(87); RET(c, 0xffffffffu); return; }
    RET(c, k32_wait((int)(uint32_t)c->rcx, (const uint64_t*)c->rdx, (int)(uint32_t)c->r8, (uint32_t)c->r9, 0));
}
static void h_WaitForMultipleObjectsEx(y0_ctx* c) {
    if (!(uint32_t)c->rcx || !c->rdx) { SETERR(87); RET(c, 0xffffffffu); return; }
    RET(c, k32_wait((int)(uint32_t)c->rcx, (const uint64_t*)c->rdx, (int)(uint32_t)c->r8, (uint32_t)c->r9, (int)(uint32_t)ARG(c, 4)));
}
static void h_Sleep(y0_ctx* c) {
    uint32_t ms = (uint32_t)c->rcx;
    if (!ms) { hn_turn_give_way(); return; }
    k32_wait(0, NULL, 0, ms, 0);
}
static void h_SleepEx(y0_ctx* c) {
    uint32_t ms = (uint32_t)c->rcx;
    int alert = (int)(uint32_t)c->rdx;
    if (!ms && !(alert && k32_self()->apcs)) { hn_turn_give_way(); RET(c, 0); return; }
    RET(c, k32_wait(0, NULL, 0, ms, alert) == 0xc0 ? 0xc0 : 0);
}
static void h_SwitchToThread(y0_ctx* c) { hn_turn_give_way(); RET(c, 1); }

static void name_of(const char* src, int wide, char* out, size_t cap) {
    out[0] = 0;
    if (!src) return;
    char tmp[256];
    if (wide) k32_w2u((const uint16_t*)src, tmp, sizeof tmp); else snprintf(tmp, sizeof tmp, "%s", src);
    const char* s = tmp;
    if (!strncasecmp(s, "Local\\", 6)) s += 6;
    else if (!strncasecmp(s, "Global\\", 7)) s += 7;
    snprintf(out, cap, "%s", s);
}

static uint64_t k32_create_named(int type, const char* nm, int wide, hobj* init) {
    char name[128];
    name_of(nm, wide, name, sizeof name);
    pthread_mutex_lock(&k32_dlk);
    if (name[0])
        for (hobj* o = named; o; o = o->next_obj)
            if (!strcmp(o->name, name)) {
                if (o->type != type) { pthread_mutex_unlock(&k32_dlk); free(init); SETERR(6); return 0; }
                o->refs++;
                pthread_mutex_unlock(&k32_dlk);
                free(init);
                uint64_t h = k32_handle_add(o);
                SETERR(183);
                return h;
            }
    if (name[0]) { snprintf(init->name, sizeof init->name, "%s", name); init->next_obj = named; named = init; }
    pthread_mutex_unlock(&k32_dlk);
    SETERR(0);
    return k32_handle_add(init);
}

uint64_t k32_open_named(int type, const char* nm, int wide) {
    char name[128];
    name_of(nm, wide, name, sizeof name);
    pthread_mutex_lock(&k32_dlk);
    for (hobj* o = named; o; o = o->next_obj)
        if (!strcmp(o->name, name)) {
            if (o->type != type) { pthread_mutex_unlock(&k32_dlk); SETERR(6); return 0; }
            o->refs++;
            pthread_mutex_unlock(&k32_dlk);
            return k32_handle_add(o);
        }
    pthread_mutex_unlock(&k32_dlk);
    SETERR(2);
    return 0;
}

static uint64_t make_event(int manual, int initial, const char* nm, int wide) {
    hobj* o = obj_new(H_EVENT);
    o->manual = manual;
    o->signaled = initial;
    return k32_create_named(H_EVENT, nm, wide, o);
}
static void h_CreateEventA(y0_ctx* c) { RET(c, make_event((int)(uint32_t)c->rdx, (int)(uint32_t)c->r8, (const char*)c->r9, 0)); }
static void h_CreateEventW(y0_ctx* c) { RET(c, make_event((int)(uint32_t)c->rdx, (int)(uint32_t)c->r8, (const char*)c->r9, 1)); }

static int event_op(uint64_t h, int set) {
    pthread_mutex_lock(&k32_dlk);
    hobj* o = k32_hget(h);
    if (!o || o->type != H_EVENT) { pthread_mutex_unlock(&k32_dlk); SETERR(6); return 0; }
    o->signaled = set;
    if (set) k32_signal(o);
    pthread_mutex_unlock(&k32_dlk);
    return 1;
}
static void h_SetEvent(y0_ctx* c) { RET(c, event_op(c->rcx, 1)); }
static void h_ResetEvent(y0_ctx* c) { RET(c, event_op(c->rcx, 0)); }

static uint64_t make_sem(long init, long max, const char* nm, int wide) {
    if (max <= 0 || init < 0 || init > max) { SETERR(87); return 0; }
    hobj* o = obj_new(H_SEM);
    o->count = init;
    o->max = max;
    return k32_create_named(H_SEM, nm, wide, o);
}
static void h_CreateSemaphoreA(y0_ctx* c) { RET(c, make_sem((int32_t)c->rdx, (int32_t)c->r8, (const char*)c->r9, 0)); }
static void h_CreateSemaphoreW(y0_ctx* c) { RET(c, make_sem((int32_t)c->rdx, (int32_t)c->r8, (const char*)c->r9, 1)); }
static void h_ReleaseSemaphore(y0_ctx* c) {
    pthread_mutex_lock(&k32_dlk);
    hobj* o = k32_hget(c->rcx);
    long add = (int32_t)c->rdx;
    if (!o || o->type != H_SEM) { pthread_mutex_unlock(&k32_dlk); SETERR(6); RET(c, 0); return; }
    if (add <= 0 || o->count + add > o->max) { pthread_mutex_unlock(&k32_dlk); SETERR(298); RET(c, 0); return; }
    long prev = o->count;
    o->count += add;
    k32_signal(o);
    pthread_mutex_unlock(&k32_dlk);
    if (c->r8) *(int32_t*)c->r8 = (int32_t)prev;
    RET(c, 1);
}

static uint64_t make_mutex(int own, const char* nm, int wide) {
    hobj* o = obj_new(H_MUTEX);
    uint64_t h = k32_create_named(H_MUTEX, nm, wide, o);
    if (h && own && k32_last_error != 183) {
        pthread_mutex_lock(&k32_dlk);
        acquire(k32_hget(h), k32_self());
        pthread_mutex_unlock(&k32_dlk);
    }
    return h;
}
static void h_CreateMutexA(y0_ctx* c) { RET(c, make_mutex((int)(uint32_t)c->rdx, (const char*)c->r8, 0)); }
static void mutex_drop(hobj* o, k32_thread* t) {
    for (int i = 0; i < t->nowned; i++)
        if (t->owned[i] == o) { t->owned[i] = t->owned[--t->nowned]; break; }
    o->owner = NULL;
    k32_signal(o);
    obj_release(o);
}
static void h_ReleaseMutex(y0_ctx* c) {
    pthread_mutex_lock(&k32_dlk);
    hobj* o = k32_hget(c->rcx);
    k32_thread* t = k32_self();
    if (!o || o->type != H_MUTEX) { pthread_mutex_unlock(&k32_dlk); SETERR(6); RET(c, 0); return; }
    if (o->owner != t) { pthread_mutex_unlock(&k32_dlk); SETERR(288); RET(c, 0); return; }
    if (--o->recursion == 0) mutex_drop(o, t);
    pthread_mutex_unlock(&k32_dlk);
    RET(c, 1);
}

// 0, or a number that no slot had before. A value stored under an older number counts as 0, so freeing a slot clears it
// for all threads and fibers.
static uint32_t fls_used[256], fls_era, fls_high;
uint32_t k32_fls_high(void) { return fls_high; }
static uint64_t fls_cb[256];

static void thread_finish(k32_thread* t, uint32_t code) {
    y0_ctx* c = y0_tls_ctx;
    for (int i = 0; i < 256; i++)
        if (fls_used[i] && fls_cb[i] && t->fls[i].era == fls_used[i] && t->fls[i].value) {
            uint64_t a[1] = { t->fls[i].value };
            t->fls[i].value = 0;
            y0_guest_call(c, fls_cb[i], 1, a);
        }
    hn_w32_tell_images(c, 3);
    pthread_mutex_lock(&k32_dlk);
    while (t->nowned) {
        hobj* o = t->owned[t->nowned - 1];
        o->abandoned = 1;
        o->recursion = 0;
        mutex_drop(o, t);
    }
    while (t->apcs) { k32_apc* a = t->apcs; t->apcs = a->next; free(a); }
    t->obj->exit_code = code;
    t->obj->signaled = 1;
    k32_signal(t->obj);
    me = NULL;
    obj_release(t->obj);
    pthread_mutex_unlock(&k32_dlk);
}

// The whole life of a thread that CreateThread made, on the thread itself, with the turn. Called by thread_entry in lib.rs.
uint32_t k32_thread_run(y0_ctx* c, k32_thread* t) {
    me = t;
    y0_tls_ctx = c;
    t->turn_id = hn_w32_turn_id();
    set_block_tid(c, t->tid);
    hn_w32_tell_images(c, 2);
    uint64_t a[1] = { t->param };
    uint32_t code = (uint32_t)y0_guest_call(c, t->start, 1, a);
    // The function may have come back on another fiber than it began on, but never on another thread's record.
    thread_finish(k32_self(), code);
    return code;
}

uint64_t k32_create_thread(uint64_t stack, uint64_t start, uint64_t param, uint32_t flags, uint32_t* tid) {
    if (!start) { SETERR(87); return 0; }
    k32_thread* t = thread_new();
    t->start = start;
    t->param = param;
    t->suspended = (flags & 4) != 0;
    // One for the thread, one for the handle, one for this function: the thread may be over before it returns.
    t->obj->refs += 2;
    uint32_t id = hn_w32_spawn(t, stack, (flags & 0x10000) != 0, 0, t->suspended);
    if (id == 0xffffffffu) {
        t->obj->refs -= 2;
        k32_release(t->obj);
        SETERR(8);
        return 0;
    }
    t->turn_id = id;
    if (tid) *tid = t->tid;
    uint64_t h = k32_handle_add(t->obj);
    k32_release(t->obj);
    return h;
}
static void h_CreateThread(y0_ctx* c) { RET(c, k32_create_thread(c->rdx, c->r8, c->r9, (uint32_t)ARG(c, 4), (uint32_t*)ARG(c, 5))); }
// As in Windows, open functions are not finished. Works on any fiber of the thread.
_Noreturn void k32_exit_thread(uint32_t code) {
    k32_thread* t = k32_self();
    if (!t->start) y0_fatal("ExitThread on a thread that CreateThread did not make");
    thread_finish(t, code);
    hn_w32_exit_thread(code);
}
static void h_ExitThread(y0_ctx* c) { k32_exit_thread((uint32_t)c->rcx); }
static hobj* thread_obj(uint64_t h) {
    hobj* o = resolve(h);
    return o && o->type == H_THREAD ? o : NULL;
}
static void h_ResumeThread(y0_ctx* c) {
    hobj* o = thread_obj(c->rcx);
    if (!o) { SETERR(6); RET(c, 0xffffffffu); return; }
    int was = o->thr->suspended;
    if (was) {
        o->thr->suspended = 0;
        if (!hn_w32_resume(o->thr->turn_id)) y0_fatal("ResumeThread: the turn scheduler does not know this thread");
    }
    RET(c, (uint32_t)was);
}
static void h_GetCurrentThreadId(y0_ctx* c) { RET(c, k32_self()->tid); }
static void h_GetCurrentThread(y0_ctx* c) { RET(c, (uint64_t)-2); }
static void h_GetCurrentProcess(y0_ctx* c) { RET(c, (uint64_t)-1); }
static void h_GetCurrentProcessId(y0_ctx* c) { RET(c, (uint32_t)getpid()); }
// The number is kept, given back, and orders the queue for turns. It never reaches macOS (plan 1.2).
static void h_SetThreadPriority(y0_ctx* c) {
    hobj* o = thread_obj(c->rcx);
    if (!o) { SETERR(6); RET(c, 0); return; }
    k32_thread* t = o->thr;
    int32_t p = (int32_t)c->rdx;
    if (p == 0x10000 || p == 0x20000) {
        if (t != k32_self()) { SETERR(87); RET(c, 0); return; }
        if ((p == 0x10000) == t->background) { SETERR(t->background ? 402 : 403); RET(c, 0); return; }
        t->background = p == 0x10000;
        RET(c, 1);
        return;
    }
    if (p != -15 && p != 15 && (p < -2 || p > 2)) { SETERR(87); RET(c, 0); return; }
    t->priority = p;
    hn_w32_set_priority(t->turn_id, p);
    RET(c, 1);
}
static void h_GetThreadPriority(y0_ctx* c) {
    hobj* o = thread_obj(c->rcx);
    if (!o || !o->thr) { SETERR(6); RET(c, 0x7fffffff); return; }
    RET(c, (uint32_t)o->thr->priority);
}

static uint8_t tls_used[1088];
// hn-image gives every thread all of its extra slots from the start.
static uint64_t* tls_slot(uint64_t teb, uint32_t i) {
    return i < 64 ? (uint64_t*)(teb + 0x1480) + i : *(uint64_t**)(teb + 0x1780) + (i - 64);
}
static void tls_clear(uint64_t teb, uint32_t i) { *tls_slot(teb, i) = 0; }
static void h_TlsAlloc(y0_ctx* c) {
    pthread_mutex_lock(&k32_dlk);
    for (uint32_t i = 0; i < 1088; i++)
        if (!tls_used[i]) {
            tls_used[i] = 1;
            hn_w32_each_environment(tls_clear, i);
            pthread_mutex_unlock(&k32_dlk);
            RET(c, i);
            return;
        }
    pthread_mutex_unlock(&k32_dlk);
    SETERR(259);
    RET(c, 0xffffffffu);
}
static void h_TlsFree(y0_ctx* c) {
    uint32_t i = (uint32_t)c->rcx;
    if (i >= 1088 || !tls_used[i]) { SETERR(87); RET(c, 0); return; }
    pthread_mutex_lock(&k32_dlk);
    tls_used[i] = 0;
    hn_w32_each_environment(tls_clear, i);
    pthread_mutex_unlock(&k32_dlk);
    RET(c, 1);
}
static void h_TlsGetValue(y0_ctx* c) {
    uint32_t i = (uint32_t)c->rcx;
    if (i >= 1088) { SETERR(87); RET(c, 0); return; }
    SETERR(0);
    RET(c, *tls_slot(c->gs_base, i));
}
static void h_TlsSetValue(y0_ctx* c) {
    uint32_t i = (uint32_t)c->rcx;
    if (i >= 1088) { SETERR(87); RET(c, 0); return; }
    *tls_slot(c->gs_base, i) = c->rdx;
    RET(c, 1);
}

static void h_FlsAlloc(y0_ctx* c) {
    for (uint32_t i = 1; i < 256; i++)
        if (!fls_used[i]) {
            fls_used[i] = ++fls_era;
            if (i >= fls_high) fls_high = i + 1;
            fls_cb[i] = c->rcx;
            RET(c, i);
            return;
        }
    SETERR(259);
    RET(c, 0xffffffffu);
}
static void h_FlsFree(y0_ctx* c) {
    uint32_t i = (uint32_t)c->rcx;
    if (i >= 256 || !fls_used[i]) { SETERR(87); RET(c, 0); return; }
    k32_local* mine = &k32_self()->fls[i];
    uint64_t a[1] = { mine->era == fls_used[i] ? mine->value : 0 }, fn = fls_cb[i];
    fls_used[i] = 0;
    if (fn && a[0]) y0_guest_call(c, fn, 1, a);
    RET(c, 1);
}
static void h_FlsSetValue(y0_ctx* c) {
    uint32_t i = (uint32_t)c->rcx;
    if (i >= 256 || !fls_used[i]) { SETERR(87); RET(c, 0); return; }
    k32_self()->fls[i] = (k32_local){ c->rdx, fls_used[i] };
    RET(c, 1);
}
static void h_FlsGetValue(y0_ctx* c) {
    uint32_t i = (uint32_t)c->rcx;
    if (i >= 256 || !fls_used[i]) { SETERR(87); RET(c, 0); return; }
    k32_local* mine = &k32_self()->fls[i];
    SETERR(0);
    RET(c, mine->era == fls_used[i] ? mine->value : 0);
}

uint32_t k32_current_tid(void) { return k32_self()->tid; }

static void h_InitializeSListHead(y0_ctx* c) { memset((void*)c->rcx, 0, 16); }
static void h_InterlockedPushEntrySList(y0_ctx* c) {
    uint64_t* h = (uint64_t*)c->rcx;
    uint64_t old = h[1];
    *(uint64_t*)c->rdx = old;
    h[1] = c->rdx;
    h[0] = ((h[0] + 1) & 0xffff) | (((h[0] >> 16) + 1) << 16);
    RET(c, old);
}
static void h_InterlockedPopEntrySList(y0_ctx* c) {
    uint64_t* h = (uint64_t*)c->rcx;
    uint64_t top = h[1];
    if (top) { h[1] = *(uint64_t*)top; h[0] = ((h[0] - 1) & 0xffff) | (((h[0] >> 16) + 1) << 16); }
    RET(c, top);
}
static void h_InterlockedFlushSList(y0_ctx* c) {
    uint64_t* h = (uint64_t*)c->rcx;
    uint64_t top = h[1];
    h[1] = 0;
    h[0] &= ~0xffffull;
    RET(c, top);
}

static void h_GetLastError(y0_ctx* c) { RET(c, k32_last_error); }
static void h_SetLastError(y0_ctx* c) { k32_last_error = (uint32_t)c->rcx; }

// What the program offers the game. HN_EXPORT is in host.h.
HN_EXPORT(CloseHandle)
HN_EXPORT(WaitForSingleObject)
HN_EXPORT(WaitForSingleObjectEx)
HN_EXPORT(WaitForMultipleObjects)
HN_EXPORT(WaitForMultipleObjectsEx)
HN_EXPORT(Sleep)
HN_EXPORT(SleepEx)
HN_EXPORT(SwitchToThread)
HN_EXPORT(CreateEventA)
HN_EXPORT(CreateEventW)
// The match controller also signals from outside the turn. SetEvent only
// touches the locked handle table. Never publish its temporary register block.
void hn_w32_SetEvent(y0_ctx* c) { h_SetEvent(c); c->rsp += 8; }
HN_EXPORT(ResetEvent)
HN_EXPORT(CreateSemaphoreA)
HN_EXPORT(CreateSemaphoreW)
HN_EXPORT(ReleaseSemaphore)
HN_EXPORT(CreateMutexA)
HN_EXPORT(ReleaseMutex)
HN_EXPORT(CreateThread)
HN_EXPORT(ExitThread)
HN_EXPORT(ResumeThread)
HN_EXPORT(GetCurrentThreadId)
HN_EXPORT(GetCurrentThread)
HN_EXPORT(GetCurrentProcess)
HN_EXPORT(GetCurrentProcessId)
HN_EXPORT(SetThreadPriority)
HN_EXPORT(GetThreadPriority)
HN_EXPORT(TlsAlloc)
HN_EXPORT(TlsFree)
HN_EXPORT(TlsGetValue)
HN_EXPORT(TlsSetValue)
HN_EXPORT(FlsAlloc)
HN_EXPORT(FlsFree)
HN_EXPORT(FlsSetValue)
HN_EXPORT(FlsGetValue)
HN_EXPORT(InitializeSListHead)
HN_EXPORT(InterlockedPushEntrySList)
HN_EXPORT(InterlockedPopEntrySList)
HN_EXPORT(InterlockedFlushSList)
HN_EXPORT(GetLastError)
HN_EXPORT(SetLastError)
