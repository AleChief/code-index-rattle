/* Первый комментарий файла. */
#include <stdio.h>
#include "util/list.h" /* хвост */
#ifdef HAVE_X
# include <x.h>
#endif

#define SQUARE(x) ((x) * (x))

/* Точка. */
struct point {
    int x, y;
    struct inner { int z; } in;
};

typedef struct node {
    struct node *next;
    int (*cmp)(const void *a, const void *b);
} node_t;

enum color { RED = 1, GREEN = SHIFT(2), BLUE };

static const struct ops table[] = {
    { "a", fn_a, MASK(1) },
    { .name = "b", .run = make(2) },
};

int forward(int a, char *b);

/* Док раз. */
/* Док два. */
static inline int add(int a, int b)
{
    return a + b;
}

node_t *node_new(struct point *p, size_t n)
{
    node_t *node = (node_t *)malloc(sizeof(*node) * n);
    struct point local = { .x = first(p), .y = 2 };
    if (node && check(node, n)) {
        node->next = NULL;
        node->cmp(p, &local);
        (*node->cmp)(p, p);
        handlers[n](node);
    }
    for (size_t i = start(); i < count(node) && !stop(i); i += step(i))
        visit(node->next)->run(i, SQUARE(2));
    switch (kind(node)) {
    case RED: red(); break;
    case GREEN: { green(); break; }
    default: return other(node) ? yes() : no();
    }
#if defined(A) && FEATURE(3)
    feature();
#else
    fallback();
#endif
    do { spin(); } while (again() && more(n));
    return (node_t *)(void *)wrap(node);
}

int (*choose(int which))(int)
{
    return which ? pick(which) : 0;
}

int old_style(a, b) int a; char *b;
{
    return add(a, *b);
}

#ifdef HAVE_X
int guarded(void) { return x_call(); }
#endif

void variadic(const char *fmt, ...) { vlog(fmt, "строка \" ( {", '(', 0x1p3, 1.5e+3); }
