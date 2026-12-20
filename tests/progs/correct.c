#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int write_all(int fd, const char *p, size_t n)
{
    while (n > 0) {
        ssize_t w = write(fd, p, n);
        if (w < 0) {
            if (errno == EINTR)
                continue;
            return -1;
        }
        p += w;
        n -= (size_t)w;
    }
    return 0;
}

static int fail(const char *what, int out)
{
    int e = errno;
    if (out >= 0)
        close(out);
    unlink("output.tmp");
    fprintf(stderr, "copy: %s: %s\n", what, strerror(e));
    return 1;
}

int main(void)
{
    char buf[4096];
    long total = 0;
    int in = open("input.txt", O_RDONLY);
    if (in < 0)
        return fail("open input.txt", -1);
    int out = open("output.tmp", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (out < 0) {
        close(in);
        return fail("open output.tmp", -1);
    }
    for (;;) {
        ssize_t n = read(in, buf, sizeof buf);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            close(in);
            return fail("read input.txt", out);
        }
        if (n == 0)
            break;
        if (write_all(out, buf, (size_t)n) != 0) {
            close(in);
            return fail("write output.tmp", out);
        }
        total += n;
    }
    close(in);
    if (fsync(out) != 0)
        return fail("fsync output.tmp", out);
    if (close(out) != 0)
        return fail("close output.tmp", -1);
    if (rename("output.tmp", "output.txt") != 0)
        return fail("rename", -1);
    char msg[64];
    int len = snprintf(msg, sizeof msg, "copied %ld bytes\n", total);
    if (write_all(1, msg, (size_t)len) != 0)
        return fail("write stdout", -1);
    return 0;
}
