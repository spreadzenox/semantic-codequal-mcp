/* CPython 3.13 PyMemAllocatorEx ABI. Resolve symbols in the pinned interpreter.
 * No host libc dependency. Install above tracemalloc for the duration of a call.
 * Count successful requests (full new size for realloc) once, even on fallback
 * from the object allocator to the raw domain. Single-threaded kernel batch.
 */
#include <stddef.h>

typedef struct {
    void *ctx;
    void *(*malloc)(void *, size_t);
    void *(*calloc)(void *, size_t, size_t);
    void *(*realloc)(void *, void *, size_t);
    void (*free)(void *, void *);
} Allocator;
extern void PyMem_GetAllocator(int, Allocator *);
extern void PyMem_SetAllocator(int, Allocator *);
extern void *PyObject_CallOneArg(void *, void *);

static Allocator saved[3];
static size_t volume, depth;
static void *record(void *ptr, size_t bytes) {
    if (--depth == 0 && ptr) volume += bytes;
    return ptr;
}
static void *allocate(void *ctx, size_t n) {
    Allocator *a = ctx;
    ++depth;
    return record(a->malloc(a->ctx, n), n);
}
static void *zero(void *ctx, size_t n, size_t w) {
    Allocator *a = ctx;
    ++depth;
    return record(a->calloc(a->ctx, n, w), n*w);
}
static void *resize(void *ctx, void *old, size_t n) {
    Allocator *a = ctx;
    ++depth;
    return record(a->realloc(a->ctx, old, n), n);
}
static void release(void *ctx, void *ptr) {
    Allocator *a = ctx;
    ++depth;
    a->free(a->ctx, ptr);
    --depth;
}
void *measure(void *fn, void *arg, size_t *bytes) {
    volume = 0;
    for (int i=0; i<3; ++i) {
        PyMem_GetAllocator(i, saved+i);
        Allocator hook = {saved+i, allocate, zero, resize, release};
        PyMem_SetAllocator(i, &hook);
    }
    void *result = PyObject_CallOneArg(fn, arg);
    for (int i=2; i>=0; --i) PyMem_SetAllocator(i, saved+i);
    *bytes = volume;
    return result;
}
