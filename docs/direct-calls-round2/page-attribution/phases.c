#define _GNU_SOURCE
#include <linux/perf_event.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <unistd.h>
#include <stdint.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <dlfcn.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
static atomic_int started=0;
static __thread int fd=-1;
static __thread uint64_t prev=0;
static __thread char line[4096];
static __thread int used;
static int out=-1;
static void setup(){struct perf_event_attr a={0};a.type=PERF_TYPE_HARDWARE;a.size=sizeof(a);a.config=PERF_COUNT_HW_INSTRUCTIONS;a.exclude_kernel=1;a.exclude_hv=1;fd=syscall(SYS_perf_event_open,&a,0,-1,-1,0);}
__attribute__((constructor)) static void init(){char *p=getenv("PHASE_COUNTER_LOG");if(p)out=syscall(SYS_openat,-100,p,0101|02000,0600);setup();}
static void record(const char *label){if(out<0||fd<0)return;uint64_t n=0;syscall(SYS_read,fd,&n,8);char b[4600];int z=snprintf(b,sizeof(b),"%ld %llu %llu %s\n",syscall(SYS_gettid),(unsigned long long)(n-prev),(unsigned long long)n,label);syscall(SYS_write,out,b,z);prev=n;}
__attribute__((destructor)) static void fini(){record("thread exit");}
static void scan(int f,const void *buf,size_t n){if(f!=2||out<0)return;const char *p=buf;for(size_t i=0;i<n;i++){if(p[i]=='\n'){line[used]=0;if(!strncmp(line,"ferroscript-load ",17)||!strncmp(line,"[timings]",9))record(line);used=0;}else if(used<4095)line[used++]=p[i];}}
ssize_t write(int f,const void *b,size_t n){ssize_t z=syscall(SYS_write,f,b,n);if(z>0)scan(f,b,z);return z;}
ssize_t writev(int f,const struct iovec *b,int n){ssize_t z=syscall(SYS_writev,f,b,n);if(z>0){size_t left=z;for(int i=0;i<n&&left;i++){size_t k=b[i].iov_len<left?b[i].iov_len:left;scan(f,b[i].iov_base,k);left-=k;}}return z;}
struct thunk{void *(*fn)(void*);void *arg;};
static void *start(void *p){struct thunk t=*(struct thunk*)p;free(p);setup();char *q=getenv("PHASE_GUEST_STOP");if(q && atomic_fetch_add(&started,1)==1){int f=syscall(SYS_openat,-100,q,0101|01000,0600);char b[64];int n=snprintf(b,sizeof(b),"%d\n",getpid());syscall(SYS_write,f,b,n);syscall(SYS_close,f);kill(getpid(),SIGSTOP);}void *r=t.fn(t.arg);record("thread exit");return r;}
int pthread_create(pthread_t *t,const pthread_attr_t *a,void *(*f)(void*),void *p){static int(*real)(pthread_t*,const pthread_attr_t*,void*(*)(void*),void*);if(!real)real=dlsym(RTLD_NEXT,"pthread_create");struct thunk *x=malloc(sizeof(*x));*x=(struct thunk){f,p};return real(t,a,start,x);}
