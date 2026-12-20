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

int main(void)
{
    const char *msg = "balance=1200\n";
    int fd = open("ledger.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        perror("open ledger.txt");
        return 1;
    }
    if (write_all(fd, msg, strlen(msg)) != 0) {
        perror("write ledger.txt");
        return 1;
    }
    fsync(fd);
    if (close(fd) != 0) {
        perror("close ledger.txt");
        return 1;
    }
    return 0;
}
