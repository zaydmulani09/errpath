#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>

int main(void)
{
    char buf[256];
    long total = 0;
    int fd = open("input.txt", O_RDONLY);
    if (fd < 0) {
        perror("open input.txt");
        return 1;
    }
    for (;;) {
        ssize_t n = read(fd, buf, sizeof buf);
        if (n < 0)
            continue;
        if (n == 0)
            break;
        total += n;
    }
    close(fd);
    char out[64];
    int len = snprintf(out, sizeof out, "%ld\n", total);
    if (write(1, out, (size_t)len) != len) {
        perror("write");
        return 1;
    }
    return 0;
}
