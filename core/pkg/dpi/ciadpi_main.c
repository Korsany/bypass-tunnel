#define main ciadpi_orig_main
#include "../../cgo/ciadpi/main.c"
#undef main

#include <getopt.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>
#include "ciadpi_bridge.h"

extern int server_fd;

static int defaults_saved = 0;
static struct params default_params;
static volatile int stop_requested = 0;

void ciadpi_reset_state(void)
{
    if (params.need_free) {
        for (int i = 0; i < params.need_free_n; i++) {
            free(params.need_free[i]);
        }
        free(params.need_free);
        params.need_free = 0;
        params.need_free_n = 0;
    }
    if (!defaults_saved) {
        memcpy(&default_params, &params, sizeof(params));
        defaults_saved = 1;
    } else {
        memcpy(&params, &default_params, sizeof(params));
    }
    optind = 1;
    opterr = 0;
    __atomic_store_n(&server_fd, 0, __ATOMIC_SEQ_CST);
    __atomic_store_n(&stop_requested, 0, __ATOMIC_SEQ_CST);
}

int ciadpi_run_args(int argc, char **argv)
{
    ciadpi_reset_state();

    int status = parse_args(argc, argv);
    if (status) {
        clear_params(0, 0);
        return status - 1;
    }
    if (__atomic_load_n(&stop_requested, __ATOMIC_SEQ_CST)) {
        clear_params(0, 0);
        return 0;
    }
    if (init() < 0) {
        clear_params(0, 0);
        return -1;
    }
    if (__atomic_load_n(&stop_requested, __ATOMIC_SEQ_CST)) {
        clear_params(0, 0);
        return 0;
    }

    int fd = listen_socket(&params.laddr);
    if (fd < 0) {
        clear_params(0, 0);
        return -1;
    }
    __atomic_store_n(&server_fd, fd, __ATOMIC_SEQ_CST);
    if (__atomic_load_n(&stop_requested, __ATOMIC_SEQ_CST)) {
        shutdown(fd, SHUT_RDWR);
        close(fd);
        __atomic_store_n(&server_fd, 0, __ATOMIC_SEQ_CST);
        clear_params(0, 0);
        return 0;
    }
    int rc = start_event_loop(fd);
    int cur = __atomic_exchange_n(&server_fd, 0, __ATOMIC_SEQ_CST);
    if (cur > 0) {
        close(cur);
    }
    clear_params(0, 0);
    return rc;
}

void ciadpi_request_stop(void)
{
    __atomic_store_n(&stop_requested, 1, __ATOMIC_SEQ_CST);
    int fd = __atomic_load_n(&server_fd, __ATOMIC_SEQ_CST);
    if (fd > 0) {
        shutdown(fd, SHUT_RDWR);
    }
}
