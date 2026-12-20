#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int main(void)
{
    char buf[512];
    memset(buf, 'x', sizeof buf);
    int fd = open("out.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        perror("open out.txt");
        return 1;
    }
    for (int i = 0; i < 16; i++)
        write(fd, buf, sizeof buf);
    if (close(fd) != 0) {
        perror("close out.txt");
        return 1;
    }
    return 0;
}
