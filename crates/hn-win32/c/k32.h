// From decanter (MIT, see LICENSE and README.md). Changed: no signals, no host threads, no devices, turns.
#pragma once
#include "host.h"
#include <pthread.h>
#include <stdint.h>

enum { H_FREE, H_FILE, H_EVENT, H_SEM, H_MUTEX, H_THREAD, H_FIND, H_PROCESS, H_IOCP };

struct k32_thread;
typedef struct hobj {
    int type;
    int refs;
    int fd;
    int manual, signaled;
    long count, max;
    struct k32_thread* owner;
    int recursion, abandoned;
    struct k32_thread* thr;
    uint64_t exit_code;
    char name[128];
    struct k32_wnode* waiters;
    int dir_count, dir_pos;
    int wide;
    uint32_t access, share, flags;
    char path[1024];
    struct hobj* next_obj;
    uint64_t dev, ino;
    int is_dir, delete_on_close, append, async;
    void* data;
    uint64_t key;
    struct hobj* port;
    struct hobj* next_open;
} hobj;

typedef struct k32_wnode { struct k32_wnode* next; struct k32_thread* t; } k32_wnode;

typedef struct k32_apc { struct k32_apc* next; uint64_t fn, arg, arg2, arg3; } k32_apc;

typedef struct { uint64_t value; uint32_t era; } k32_local;

typedef struct k32_thread {
    uint32_t tid;
    uint32_t turn_id;
    hobj* obj;
    pthread_cond_t cv;
    k32_apc* apcs;
    hobj* owned[64];
    int nowned;
    k32_local fls[256];
    int priority, background, suspended;
    struct k32_thread* next;
    uint64_t start, param;
} k32_thread;

// Guards everything in the tables here. Order: first the turn, then this. Nobody waits for the turn while holding it.
extern pthread_mutex_t k32_dlk;
extern __thread uint32_t k32_last_error;
#define SETERR(e) (k32_last_error = (uint32_t)(e))

uint64_t k32_handle_add(hobj* o);
hobj* k32_hget(uint64_t h);
hobj* k32_hget_type(uint64_t h, int type);
// Keeps an object while its thread is without the turn.
void k32_hold(hobj* o);
void k32_release(hobj* o);
k32_thread* k32_self(void);
void k32_signal(hobj* o);
int k32_close(uint64_t h);
hobj* k32_obj_new(int type);
void k32_queue_apc(k32_thread* t, uint64_t fn, uint64_t a, uint64_t b, uint64_t c);
// Waits on `cv`, which goes with `m`, without the turn. Returns holding both again. `rel` is null for no limit.
void k32_sleep(pthread_cond_t* cv, pthread_mutex_t* m, const struct timespec* rel);
void k32_file_destroy(hobj* o);
#define k32_alloc(heap, n, zero) hn_guest_alloc(n, zero)
#define k32_free(p) hn_guest_free(p)

void k32_w2u(const uint16_t* w, char* out, size_t cap);
size_t k32_u2w(const char* s, uint16_t* out, size_t cap);
size_t k32_wlen(const uint16_t* s);
int k32_a2w(const char* s, int n, uint16_t* out, int cap);
int k32_w2a(const uint16_t* s, int n, char* out, int cap);
int k32_w_to_acp(uint16_t w, uint8_t* out);
const char* k32_user_root(void);
char* k32_env_strings(void);
const char* k32_cmdline(void);
// The macOS path of a Windows path.
int k32_to_host(const char* win, char* host);
// False, with "access denied", for a macOS path outside the player's own folder. The game's files are the player's originals.
int k32_may_write(const char* host);
// One more macOS folder, without symbolic links, that the game may write in.
void k32_file_allow(const char* root);
uint32_t k32_errno(int e);
uint64_t k32_filetime_now(void);

#define INVALID_HANDLE 0xffffffffffffffffull
#define W2U(src, dst) char dst[1024]; k32_w2u((const uint16_t*)(src), dst, sizeof dst)
