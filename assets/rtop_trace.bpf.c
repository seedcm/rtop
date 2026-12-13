#include <linux/bpf.h>
#include <linux/types.h>
#include <bpf/bpf_helpers.h>

#define MAX_PATH 256

struct event {
    __u32 pid;
    __u32 kind;
    __u64 arg;
    char path[MAX_PATH];
};

struct {
    __uint(type, BPF_MAP_TYPE_RINGBUF);
    __uint(max_entries, 1 << 20);
} events SEC(".maps");

struct {
    __uint(type, BPF_MAP_TYPE_ARRAY);
    __uint(max_entries, 1);
    __type(key, __u32);
    __type(value, __u32);
} target SEC(".maps");

struct trace_entry {
    unsigned short type;
    unsigned char flags;
    unsigned char preempt_count;
    int pid;
};

struct sys_enter {
    struct trace_entry ent;
    long id;
    unsigned long args[6];
};

static __always_inline int emit(__u32 kind, __u64 arg, const char *path) {
    __u32 key = 0;
    __u32 *wanted = bpf_map_lookup_elem(&target, &key);
    if (!wanted) {
        return 0;
    }
    __u32 pid = bpf_get_current_pid_tgid() >> 32;
    if (pid != *wanted) {
        return 0;
    }
    struct event *event = bpf_ringbuf_reserve(&events, sizeof(*event), 0);
    if (!event) {
        return 0;
    }
    event->pid = pid;
    event->kind = kind;
    event->arg = arg;
    if (path) {
        bpf_probe_read_user_str(event->path, sizeof(event->path), path);
    }
    bpf_ringbuf_submit(event, 0);
    return 0;
}

SEC("tracepoint/syscalls/sys_enter_openat")
int trace_openat(struct sys_enter *ctx) {
    return emit(1, 0, (const char *)ctx->args[1]);
}

SEC("tracepoint/syscalls/sys_enter_execve")
int trace_exec(struct sys_enter *ctx) {
    return emit(2, 0, (const char *)ctx->args[0]);
}

SEC("tracepoint/syscalls/sys_enter_connect")
int trace_connect(struct sys_enter *ctx) {
    return emit(3, ctx->args[0], 0);
}

char LICENSE[] SEC("license") = "GPL";

