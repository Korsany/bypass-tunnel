#define main ciadpi_orig_main
#include "../../cgo/ciadpi/main.c"
#undef main

#include <getopt.h>
#include <string.h>
#include <sys/socket.h>
#include "ciadpi_bridge.h"

extern int server_fd;

static int defaults_saved = 0;
static struct params default_params;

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
}

int ciadpi_run_args(int argc, char **argv)
{
    ciadpi_reset_state();

    int status = parse_args(argc, argv);
    if (status) {
        clear_params(0, 0);
        return status - 1;
    }
    if (init() < 0) {
        clear_params(0, 0);
        return -1;
    }

    int fd = listen_socket(&params.laddr);
    if (fd < 0) {
        clear_params(0, 0);
        return -1;
    }
    int rc = start_event_loop(fd);
    server_fd = 0;
    clear_params(0, 0);
    return rc;
}

void ciadpi_request_stop(void)
{
    if (server_fd > 0) {
        shutdown(server_fd, SHUT_RDWR);
    }
}
