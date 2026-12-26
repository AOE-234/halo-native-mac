// Goes only into the program that records (record.zsh), never into the app. The game ends its process without the clean-up in
// which clang's library would write the recording, so this writes it HN_DUMP seconds after the start. What was counted in the
// first HN_FROM seconds, while the match was loading, is thrown away.
// Compiled with -fprofile-generate for the word that says what kind of recording it is: ld -r hides the engines' own.
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#define QUIET __attribute__((no_profile_instrument_function))
int __llvm_profile_write_file(void);
void __llvm_profile_reset_counters(void);

QUIET static void* record(void* unused) {
    (void)unused;
    const char* from = getenv("HN_FROM");
    int skip = from ? atoi(from) : 0, end = atoi(getenv("HN_DUMP"));
    for (int s = 0; s < end; s++) {
        if (s == skip) __llvm_profile_reset_counters();
        sleep(1);
    }
    fprintf(stderr, "[record] %s\n", __llvm_profile_write_file() ? "could not write" : "written");
    return NULL;
}
QUIET __attribute__((constructor)) static void start(void) {
    pthread_t thread;
    if (getenv("HN_DUMP")) pthread_create(&thread, NULL, record, NULL);
}
