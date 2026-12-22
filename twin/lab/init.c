#include <sys/mount.h>
#include <unistd.h>
int main(void){ mount("proc","/proc","proc",0,0); mount("dev","/dev","devtmpfs",0,0);
 if(!fork()){ char*e[]={"LD_LIBRARY_PATH=/lib",0}; char*a[]={"/svc",0}; execve("/svc",a,e); _exit(1);} for(;;) pause(); }
