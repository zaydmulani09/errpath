#include <stdio.h>

int main(void)
{
    FILE *f = fopen("notes.txt", "w");
    if (!f) {
        perror("notes.txt");
        return 1;
    }
    for (int i = 1; i <= 300; i++)
        fprintf(f, "note %d: remember to check return values\n", i);
    fclose(f);
    printf("saved 300 notes\n");
    return 0;
}
