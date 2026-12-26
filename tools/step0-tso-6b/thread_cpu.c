// Per-thread CPU time of every process whose name contains one of the given words, 4 times a second.
// usage: thread_cpu OUT.csv SECONDS WORD...   (reads only; needs no special permission for one's own processes)
#include <libproc.h>
#include <mach/mach_time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <time.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc < 4) return 2;
    FILE *out = fopen(argv[1], "w");
    if (!out) return 3;
    fprintf(out, "t_ms,pid,process,thread,name,user_ns,system_ns,running\n");
    double seconds = atof(argv[2]);
    uint64_t begin = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    for (;;) {
        uint64_t t = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - begin;
        if ((double)t > seconds * 1e9) break;
        static pid_t pids[8192];
        int n = proc_listpids(PROC_UID_ONLY, getuid(), pids, sizeof pids) / (int)sizeof *pids;
        for (int i = 0; i < n; i++) {
            char path[PROC_PIDPATHINFO_MAXSIZE] = "", name[256] = "";
            proc_name(pids[i], name, sizeof name);
            proc_pidpath(pids[i], path, sizeof path);
            int want = 0;
            for (int a = 3; a < argc; a++) want |= strstr(name, argv[a]) || strstr(path, argv[a]);
            if (!want || pids[i] == getpid()) continue;
            static uint64_t threads[2048];
            int m = proc_pidinfo(pids[i], PROC_PIDLISTTHREADS, 0, threads, sizeof threads) / (int)sizeof *threads;
            for (int k = 0; k < m; k++) {
                struct proc_threadinfo h;
                if (proc_pidinfo(pids[i], PROC_PIDTHREADINFO, threads[k], &h, sizeof h) != sizeof h) continue;
                for (char *c = h.pth_name; *c; c++) if (*c == ',') *c = ' ';
                fprintf(out, "%llu,%d,%s,%llx,%s,%llu,%llu,%d\n", t / 1000000, pids[i], name, threads[k], h.pth_name,
                        h.pth_user_time, h.pth_system_time, h.pth_run_state == 1);
            }
        }
        fflush(out);
        usleep(250000);
    }
    return 0;
}
