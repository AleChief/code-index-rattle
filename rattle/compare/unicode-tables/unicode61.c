/*
** Снимает правила токенайзера unicode61 с самого FTS5, по одному коду за раз.
**
**   gcc -w -DSQLITE_ENABLE_FTS5 -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_LOAD_EXTENSION \
**       -I ПАПКА_С_sqlite3.c unicode61.c -lm -o unicode61
**   ./unicode61 rules > ../../crates/ci_words/tests/unicode61.txt
**   ./unicode61 table        — строки таблицы SEPARATORS в ci_words/src/tables.rs
**   ./unicode61 folds > ../../crates/ci_words/tests/case.txt
*/
#include "sqlite3.c"

static char aText[4][32];
static int nText;

static int keep(void *p, int flags, const char *z, int n, int a, int b){
  if( nText<4 ){ memcpy(aText[nText], z, n); aText[nText][n] = 0; }
  nText++;
  return SQLITE_OK;
}

static int put(char *z, unsigned c){
  unsigned char *a = (unsigned char*)z, *b = a;
  WRITE_UTF8(b, c);
  return b-a;
}

static void split(Fts5Tokenizer *p, const char *z, int n){
  nText = 0;
  fts5UnicodeTokenize(p, 0, 0, z, n, keep);
}

/* '+' - символ токена, '~' - только продолжает его, '-' - разделяет. */
static char kind(Fts5Tokenizer *p, unsigned c, unsigned *pFold){
  char z[16];
  int n = put(z, c), isToken;
  split(p, z, n);
  isToken = nText==1;
  z[0] = 'a'; n = 1+put(z+1, c); z[n++] = 'b';
  split(p, z, n);
  *pFold = 0;
  if( nText!=1 ) return isToken ? '?' : '-';
  n = strlen(aText[0]);
  if( n>2 ){
    const unsigned char *a = (unsigned char*)&aText[0][1], *b = (unsigned char*)&aText[0][n-1];
    READ_UTF8(a, b, *pFold);
  }
  return isToken ? '+' : '~';
}

int main(int argc, char **argv){
  sqlite3 *db;
  const char *aNone[1] = {0};
  Fts5Tokenizer *p = 0;
  const char *zWhat = argc>1 ? argv[1] : "rules";
  unsigned c, iFold, iFrom = 0;
  int iShift = 0;
  char eNow = 0;
  sqlite3_open(":memory:", &db);
  if( fts5UnicodeCreate(0, aNone, 0, &p) ) return 1;
  if( strcmp(zWhat, "folds")==0 ){
    for(c=0; c<0x110000; c++){
      iFold = sqlite3Fts5UnicodeFold(c, 0);
      if( iFold!=c ) printf("%x %x\n", c, iFold);
    }
    return 0;
  }
  for(c=0; c<=0x110000; c++){
    char e = 0;
    int shift = 0;
    if( c<0x110000 && (c<0xD800 || c>0xDFFF) ){
      e = kind(p, c, &iFold);
      if( e=='?' ) return 2;
      if( iFold ) shift = (int)iFold-(int)c;
      if( e=='~' && iFold ) return 3;
      if( strcmp(zWhat, "table")==0 ){ e = e=='+' || c<128 ? 0 : '-'; shift = 0; }
    }
    if( e==eNow && shift==iShift ) continue;
    if( eNow ){
      if( strcmp(zWhat, "table")==0 ) printf("    (%u, %u),\n", iFrom, c-1);
      else printf("%x %x %c %d\n", iFrom, c-1, eNow, iShift);
    }
    iFrom = c; eNow = e; iShift = shift;
  }
  return 0;
}
