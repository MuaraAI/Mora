// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <microhttpd.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

enum { CONNECTION_LIMIT = 8, REQUEST_SECONDS = 15, POLL_MS = 100, PROMPT_BYTES = 15 };

struct host {
    char *worker;
    char *model_env;
    char authority[32];
    atomic_bool busy;
    atomic_bool stopping;
};

struct stream {
    struct host *host;
    pid_t pid;
    int pipe;
    int client;
    time_t deadline;
    char first[256];
    size_t first_size;
    size_t first_offset;
};

static time_t monotonic_seconds(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) abort();
    return now.tv_sec;
}

static int reap(pid_t pid) {
    int status;
    pid_t result;
    do { result = waitpid(pid, &status, 0); } while (result < 0 && errno == EINTR);
    return result == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

static void release_stream(void *cls) {
    struct stream *s = cls;
    close(s->pipe);
    if (s->pid > 0) {
        kill(s->pid, SIGKILL);
        reap(s->pid);
    }
    atomic_store(&s->host->busy, 0);
    free(s);
}

static ssize_t read_worker(struct stream *s, char *buf, size_t size) {
    struct pollfd fds[] = {{s->pipe, POLLIN, 0}, {s->client, 0, 0}};
    while (!atomic_load(&s->host->stopping) && monotonic_seconds() < s->deadline) {
        int ready = poll(fds, 2, POLL_MS);
        if (ready < 0 && errno != EINTR) break;
        if (ready <= 0) continue;
        if (fds[1].revents || (fds[0].revents & (POLLERR | POLLNVAL))) break;
        if (fds[0].revents & (POLLIN | POLLHUP)) {
            ssize_t n = read(s->pipe, buf, size);
            if (n > 0) return n;
            if (n < 0 && errno == EINTR) continue;
            if (n < 0) break;
            int status;
            pid_t result = waitpid(s->pid, &status, WNOHANG);
            if (result == 0) {
                if (poll(&fds[1], 1, POLL_MS) > 0) break;
                continue;
            }
            if (result < 0 && errno == EINTR) continue;
            int ok = result == s->pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
            s->pid = -1;
            return ok ? MHD_CONTENT_READER_END_OF_STREAM : MHD_CONTENT_READER_END_WITH_ERROR;
        }
    }
    return MHD_CONTENT_READER_END_WITH_ERROR;
}

static ssize_t read_stream(void *cls, uint64_t pos, char *buf, size_t size) {
    struct stream *s = cls;
    (void)pos;
    size_t remaining = s->first_size - s->first_offset;
    if (remaining == 0) return read_worker(s, buf, size);
    size_t n = remaining < size ? remaining : size;
    memcpy(buf, s->first + s->first_offset, n);
    s->first_offset += n;
    return (ssize_t)n;
}

static int start_worker(struct stream *s, const char *prompt) {
    int fds[2];
    if (pipe2(fds, O_CLOEXEC) != 0) return -1;
    posix_spawn_file_actions_t actions;
    int rc = posix_spawn_file_actions_init(&actions);
    if (rc == 0) {
        rc = posix_spawn_file_actions_adddup2(&actions, fds[1], STDOUT_FILENO);
        if (rc == 0) {
            char env_prompt[sizeof "MORA_TEXT_PROMPT=" + PROMPT_BYTES];
            snprintf(env_prompt, sizeof env_prompt, "MORA_TEXT_PROMPT=%s", prompt);
            char *args[] = {"env", "MORA_TEXT_MODE=stream", s->host->model_env,
                            env_prompt, "stdbuf", "-oL", "--", s->host->worker, NULL};
            rc = posix_spawnp(&s->pid, args[0], &actions, NULL, args, environ);
        }
        posix_spawn_file_actions_destroy(&actions);
    }
    close(fds[1]);
    if (rc != 0) { close(fds[0]); return -1; }
    s->pipe = fds[0];
    return 0;
}

static enum MHD_Result reply(struct MHD_Connection *c, unsigned code, const char *message) {
    struct MHD_Response *r = MHD_create_response_from_buffer(strlen(message), (void *)message, MHD_RESPMEM_PERSISTENT);
    if (!r) return MHD_NO;
    enum MHD_Result result = MHD_queue_response(c, code, r);
    MHD_destroy_response(r);
    return result;
}

static enum MHD_Result handle(void *cls, struct MHD_Connection *c, const char *url,
                             const char *method, const char *version, const char *upload,
                             size_t *upload_size, void **request) {
    (void)version; (void)upload; (void)upload_size; (void)request;
    struct host *host = cls;
    if (strcmp(url, "/infer") != 0) return reply(c, 404, "not found\n");
    if (strcmp(method, "GET") != 0) return reply(c, 405, "GET required\n");
    const char *authority = MHD_lookup_connection_value(c, MHD_HEADER_KIND, "Host");
    const char *site = MHD_lookup_connection_value(c, MHD_HEADER_KIND, "Sec-Fetch-Site");
    if (!authority || strcmp(authority, host->authority) != 0 ||
        MHD_lookup_connection_value(c, MHD_HEADER_KIND, "Origin") ||
        (site && strcmp(site, "same-origin") != 0 && strcmp(site, "none") != 0)) {
        return reply(c, 403, "loopback requests only\n");
    }
    const char *prompt;
    size_t prompt_size;
    if (MHD_lookup_connection_value_n(c, MHD_GET_ARGUMENT_KIND, "prompt", sizeof "prompt" - 1,
                                      &prompt, &prompt_size) != MHD_YES) {
        prompt = "Pagi";
        prompt_size = sizeof "Pagi" - 1;
    }
    if (!prompt || prompt_size == 0 || prompt_size > PROMPT_BYTES || memchr(prompt, 0, prompt_size)) {
        return reply(c, 400, "prompt must be 1–15 bytes without NUL\n");
    }
    char prompt_arg[PROMPT_BYTES + 1];
    memcpy(prompt_arg, prompt, prompt_size);
    prompt_arg[prompt_size] = 0;
    const union MHD_ConnectionInfo *info = MHD_get_connection_info(c, MHD_CONNECTION_INFO_CONNECTION_FD);
    if (!info) return MHD_NO;
    if (atomic_load(&host->stopping) || atomic_exchange(&host->busy, 1)) return reply(c, 503, "worker busy\n");
    struct stream *s = malloc(sizeof *s);
    if (!s) { atomic_store(&host->busy, 0); return MHD_NO; }
    *s = (struct stream){.host = host, .pid = -1, .client = info->connect_fd,
                         .deadline = monotonic_seconds() + REQUEST_SECONDS};
    if (start_worker(s, prompt_arg) < 0) {
        free(s);
        atomic_store(&host->busy, 0);
        return reply(c, 503, "worker unavailable\n");
    }
    ssize_t first = read_worker(s, s->first, sizeof s->first);
    if (first <= 0) {
        release_stream(s);
        return reply(c, 502, "inference worker did not start a stream\n");
    }
    s->first_size = (size_t)first;
    struct MHD_Response *r = MHD_create_response_from_callback(MHD_SIZE_UNKNOWN, sizeof s->first, read_stream, s, release_stream);
    if (!r) { release_stream(s); return MHD_NO; }
    enum MHD_Result result = MHD_NO;
    if (MHD_add_response_header(r, "Content-Type", "text/event-stream") == MHD_YES) {
        result = MHD_queue_response(c, 200, r);
    }
    MHD_destroy_response(r);
    return result;
}

int main(int argc, char **argv) {
    if (argc != 4) { fprintf(stderr, "usage: %s <worker> <model.gguf> <port>\n", argv[0]); return 2; }
    char *end;
    long port = strtol(argv[3], &end, 10);
    if (!argv[3][0] || *end || port < 1 || port > 65535 || access(argv[1], X_OK) || access(argv[2], R_OK)) {
        fputs("invalid worker, model, or port\n", stderr);
        return 2;
    }
    struct host host = {.worker = argv[1]};
    snprintf(host.authority, sizeof host.authority, "127.0.0.1:%ld", port);
    if (asprintf(&host.model_env, "MORA_TEXT_MODEL=%s", argv[2]) < 0) return 1;
    sigset_t signals;
    sigemptyset(&signals);
    sigaddset(&signals, SIGTERM);
    sigaddset(&signals, SIGINT);
    if (pthread_sigmask(SIG_BLOCK, &signals, NULL) != 0) { free(host.model_env); return 1; }
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons((uint16_t)port),
                               .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
    struct MHD_Daemon *daemon = MHD_start_daemon(MHD_USE_INTERNAL_POLLING_THREAD | MHD_USE_THREAD_PER_CONNECTION,
        (uint16_t)port, NULL, NULL, handle, &host, MHD_OPTION_SOCK_ADDR, (struct sockaddr *)&addr,
        MHD_OPTION_CONNECTION_LIMIT, (unsigned)CONNECTION_LIMIT,
        MHD_OPTION_CONNECTION_MEMORY_LIMIT, (size_t)16384,
        MHD_OPTION_CONNECTION_TIMEOUT, (unsigned)REQUEST_SECONDS, MHD_OPTION_END);
    if (!daemon) { fputs("cannot start HTTP listener\n", stderr); free(host.model_env); return 1; }
    printf("Listening on 127.0.0.1:%ld\n", port);
    fflush(stdout);
    int signo;
    int result = sigwait(&signals, &signo);
    atomic_store(&host.stopping, 1);
    MHD_stop_daemon(daemon);
    free(host.model_env);
    return result != 0;
}
