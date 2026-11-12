#define _GNU_SOURCE
#include <unistd.h>
#include <stdlib.h>
#include <stdio.h>
#include <fcntl.h>
__attribute__((constructor)) static void init(){char *p=getenv("ANON_PID_LOG");if(p){int f=open(p,O_WRONLY|O_CREAT|O_TRUNC,0600);if(f>=0){char b[32];int n=snprintf(b,sizeof(b),"%d\n",getpid());write(f,b,n);close(f);}}}
