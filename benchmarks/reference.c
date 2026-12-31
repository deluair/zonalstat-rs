#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static long long now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

int main(int argc, char **argv) {
    if (argc != 5) return 1;
    FILE *file = fopen(argv[1], "rb");
    if (!file || fseek(file, 0, SEEK_END)) return 1;
    long n = ftell(file) / 16;
    rewind(file);
    double *x = malloc(2 * n * sizeof(double));
    if (!x || fread(x, sizeof(double), 2*n, file) != 2*n) return 1;
    fclose(file);
    long span = atol(argv[4]);
    if (span <= 0 || n % span) return 1;
    double *data = x;
    int repeats = atoi(argv[2]), runs = atoi(argv[3]);
    for (int r = -2; r < runs; ++r) {
        long long start = now();
        double mass = 0, sum = 0;
        for (int k = 0; k < repeats; ++k) {
            __asm__ volatile("" ::: "memory");
            for (long base = 0; base < n; base += span) {
                x = data + base;
                double *w = x + n;
                double m[8] = {0}, s[8] = {0};
                long i = 0;
                for (; i+8 <= span; i+=8) {
                    for (int j = 0; j < 8; ++j) {
                        m[j] += w[i+j];
                        s[j] += x[i+j] * w[i+j];
                    }
                }
                double a = 0, b = 0;
                for (int j = 0; j < 8; ++j) { a += m[j]; b += s[j]; }
                for (; i < span; ++i) { a += w[i]; b += x[i]*w[i]; }
                mass += a;
                sum += b;
            }
        }
        long long elapsed = now() - start;
        if (r >= 0) printf("%lld %.17g %.17g\n", elapsed, mass, sum);
    }
    free(data);
}
