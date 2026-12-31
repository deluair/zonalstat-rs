#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static long long now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC_RAW, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

static inline void accumulate(double *restrict m, double *restrict s,
                              const double *x, const double *w) {
    for (int j = 0; j < 8; ++j) {
        m[j] += w[j];
        s[j] += x[j] * w[j];
    }
}

static inline double fold(const double *a) {
    return ((a[0] + a[4]) + (a[2] + a[6])) + ((a[1] + a[5]) + (a[3] + a[7]));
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
                for (; i+64 <= span; i+=64) {
                    for (int j = 0; j < 64; j+=8)
                        accumulate(m, s, x+i+j, w+i+j);
                }
                for (; i+8 <= span; i+=8)
                    accumulate(m, s, x+i, w+i);
                double a = fold(m), b = fold(s);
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
