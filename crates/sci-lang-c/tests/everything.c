#ifndef EVERYTHING_H
#define EVERYTHING_H

#include <stdio.h>
#include "local/list.h"
#pragma once
#pragma omp parallel

#define LIMIT 10
#define NAME "name"
#define BYTE unsigned char
#define EMPTY
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define SWAP(t, a, b) do { t tmp = a; a = b; b = tmp; } while (0)
#define JOIN(a, b) a##_##b
#define LOG(fmt, ...) printf(#fmt, __VA_ARGS__)

#if defined(LINUX) && LIMIT > 3
typedef int handle_t;
#elif defined(MAC)
typedef long handle_t;
#else
typedef void *handle_t;
#endif

#ifdef __cplusplus
extern "C" {
#endif

struct forward;
typedef struct point { int x, y; } point_t, *point_ref;
typedef struct { unsigned flags : 3; char name[LIMIT]; int (*run)(int, char *); } job;
typedef int (*callback)(const char *, ...);
enum color { RED, GREEN = 2, BLUE };
union number { int i; double d; };
struct outer { struct { int a; } inner; enum { ON, OFF } state; };

extern int shared;
static const char *const names[] = { "a", "b", [4] = "c" };
static struct point origin = { .x = 1, .y = -2 };
int grid[3][LIMIT + 1] = { { 1, 2 }, { 3 } };
int (*table[4])(void);

API_EXPORT int exported(int x);
static INLINE unsigned int inlined(void) { return 1u; }
int noreturn_macro(void) ATTR_NORETURN;
__attribute__((format(printf, 1, 2))) int log_it(const char *fmt, ...);

int old(a, b)
    int a;
    char *b;
{
    return a + *b;
}

void (*handler(int sig, void (*f)(int)))(int) { return f; }

DEFINE_LIST(things)

TEST(suite, name) {
    CHECK(1 == 1);
}

static int flow(struct point *p, int n, char **argv)
{
    int i = 0, *q = &n, j;
    register long total = 0L;
    i = j = 0;
    p->x += p->y << 2 | ~n & 0xffU ^ 1;
    total = (long)i * sizeof(struct point) / sizeof *p % 7;
    for (i = 0, j = 1; i < n && j; i++, --j) {
        if (!p) continue;
        else if (n > 3) break;
        else total -= *q;
    }
    for (;;) { break; }
    while (n--) total++;
    do { total = total ? total : 1; } while (total < 10);
    switch (n) {
    case 1:
    case 2:
        total = 1;
        break;
#ifdef EXTRA
    case 3:
        total = 3;
#endif
    case 'a' ... 'z':
        break;
    default:
        goto done;
    }
#ifdef DEBUG
    if (n > 1)
#else
    if (n > 2)
#endif
    {
        puts("cut");
    }
    list_for_each(pos, &p->list) {
        use(container_of(pos, struct point, list));
    }
    WITH_LOCK(p) {
        n = va_arg(args, unsigned int);
    }
    point_t local = (point_t){ .x = 1 };
    struct point copy;
    copy = *p;
    n = ({ int t = 1; t; });
    n = n ?: 4;
    printf("%" PRIu64 "\n" "x", total);
    printf("a" "b", 1.5f, 'c', L"wide", NULL, 1e3);
    (*table[0])();
    asm volatile("nop" : "=r"(n) : "r"(i) : "memory");
    n = _Generic(n, int: 1, default: 2);
    n = offsetof(struct point, x);
    static void *jumps[] = { &&done, &&again };
    goto *jumps[n];
again:
    n = (n, 3);
done:
    return total;
}

#ifdef __cplusplus
}
#endif

#endif
