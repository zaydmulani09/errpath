#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static char *label(void)
{
    char *s = malloc(32);
    if (!s) {
        perror("malloc");
        exit(1);
    }
    strcpy(s, "sum");
    return s;
}

int main(void)
{
    char *name = label();
    size_t n = 8 << 20;
    unsigned char *p = malloc(n);
    memset(p, 1, n);
    unsigned long sum = 0;
    for (size_t i = 0; i < n; i += 4096)
        sum += p[i];
    char out[64];
    int len = snprintf(out, sizeof out, "%s %lu\n", name, sum);
    if (write(1, out, (size_t)len) != len) {
        perror("write");
        return 1;
    }
    return 0;
}
