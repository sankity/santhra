#pragma once
// CTranslate2 (built by ct2rs-sys) calls pthread_setaffinity_np on __linux__;
// bionic only gained it in API 36. Thread affinity is a perf hint, so no-op it
// when compiling against pre-36 headers. Force-included via CXXFLAGS by
// scripts/android.sh; inert everywhere else (host builds, API 36+ headers).
#if defined(__ANDROID__) && defined(__cplusplus) && \
    defined(__ANDROID_API__) && __ANDROID_API__ < 36
#include <pthread.h>
#include <sched.h>
static inline int pthread_setaffinity_np(pthread_t, size_t, const cpu_set_t *) {
    return 0;
}
#endif
