#include <unistd.h>
#include <signal.h>
int main(void) {
    signal(SIGTERM, SIG_DFL);
    for (;;) pause();
}
