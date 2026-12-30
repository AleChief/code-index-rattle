// LD_PRELOAD: readdir отдаёт записи по возрастанию имён, чтобы порядок обхода
// оригинала не зависел от файловой системы.
#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
struct slot { DIR *d; struct dirent64 **v; int n, i; struct slot *next; };
static struct slot *head; static pthread_mutex_t m = PTHREAD_MUTEX_INITIALIZER;
static int cmp(const void *a, const void *b) {
  // У папки сравнивается имя с `/`: тогда файлы идут по полному пути, как у порта.
  struct dirent64 *l = *(struct dirent64 **)a, *r = *(struct dirent64 **)b;
  char x[258], y[258];
  strcat(strcpy(x, l->d_name), l->d_type == DT_DIR ? "/" : "");
  strcat(strcpy(y, r->d_name), r->d_type == DT_DIR ? "/" : "");
  return strcmp(x, y);
}
struct dirent64 *readdir64(DIR *d) {
  static struct dirent64 *(*real)(DIR *);
  if (!real) real = dlsym(RTLD_NEXT, "readdir64");
  pthread_mutex_lock(&m);
  struct slot *s = head;
  while (s && s->d != d) s = s->next;
  if (!s) {
    s = calloc(1, sizeof *s); s->d = d;
    int cap = 0; struct dirent64 *e;
    while ((e = real(d))) {
      if (s->n == cap) { cap = cap ? cap * 2 : 64; s->v = realloc(s->v, cap * sizeof *s->v); }
      struct dirent64 *c = malloc(sizeof *c); memset(c, 0, sizeof *c);
      memcpy(c, e, e->d_reclen < sizeof *c ? e->d_reclen : sizeof *c);
      s->v[s->n++] = c;
    }
    if (s->n) qsort(s->v, s->n, sizeof *s->v, cmp);
    s->next = head; head = s;
  }
  struct dirent64 *r = s->i < s->n ? s->v[s->i++] : NULL;
  pthread_mutex_unlock(&m);
  if (!r) errno = 0;
  return r;
}
struct dirent *readdir(DIR *d) { return (struct dirent *)readdir64(d); }
int closedir(DIR *d) {
  static int (*real)(DIR *);
  if (!real) real = dlsym(RTLD_NEXT, "closedir");
  pthread_mutex_lock(&m);
  struct slot **p = &head;
  while (*p && (*p)->d != d) p = &(*p)->next;
  if (*p) { struct slot *s = *p; *p = s->next; for (int i = 0; i < s->n; i++) free(s->v[i]); free(s->v); free(s); }
  pthread_mutex_unlock(&m);
  return real(d);
}
