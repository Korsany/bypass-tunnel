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
    if (!defaults_saved) {
        memcpy(&default_params, &params, sizeof(params));
        defaults_saved = 1;
    } else {
        memcpy(&params, &default_params, sizeof(params));
    }
    optind = 1;
    opterr = 0;
    server_fd = 0;
    stop_requested = 0;
}

int ciadpi_run_args(int argc, char **argv)
{
    ciadpi_reset_state();

    int status = parse_args(argc, argv);
    if (status) {
        clear_params(0, 0);
        return status - 1;
    }
    if (stop_requested) {
        clear_params(0, 0);
        return 0;
    }
    if (init() < 0) {
        clear_params(0, 0);
        return -1;
    }
    if (stop_requested) {
        clear_params(0, 0);
        return 0;
    }

    int fd = listen_socket(&params.laddr);
    if (fd < 0) {
        clear_params(0, 0);
        return -1;
    }
    server_fd = fd;
    if (stop_requested) {
        shutdown(fd, SHUT_RDWR);
        close(fd);
        server_fd = 0;
        clear_params(0, 0);
        return 0;
    }
    int rc = start_event_loop(fd);
    if (server_fd > 0) {
        close(server_fd);
    }
    server_fd = 0;
    clear_params(0, 0);
    return rc;
}

void ciadpi_request_stop(void)
{
    stop_requested = 1;
    int fd = server_fd;
    if (fd > 0) {
        shutdown(fd, SHUT_RDWR);
    }
}
