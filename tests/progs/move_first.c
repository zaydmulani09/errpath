#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

int main(void)
{
    static char buf[1 << 16];
    int in = open("input.txt", O_RDONLY);
    if (in < 0) {
        perror("open input.txt");
        return 1;
    }
    ssize_t n = read(in, buf, sizeof buf);
    if (n < 0) {
        perror("read input.txt");
        return 1;
    }
    close(in);
    if (unlink("input.txt") != 0) {
        perror("unlink input.txt");
        return 1;
    }
    int out = open("moved.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (out < 0) {
        perror("open moved.txt");
        return 1;
    }
    if (write(out, buf, (size_t)n) != n) {
        perror("write moved.txt");
        unlink("moved.txt");
        return 1;
    }
    if (close(out) != 0) {
        perror("close moved.txt");
        return 1;
    }
    return 0;
}
