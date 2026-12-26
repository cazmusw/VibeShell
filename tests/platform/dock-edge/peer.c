/* Compile with: cc -std=c11 -Iintegrations/labwc-dock-edge peer.c */
#define _GNU_SOURCE
#include <assert.h>
#include <sys/un.h>
#include <sys/wait.h>
#include "edge-peer.h"

int main(void)
{
	int pair[2];
	assert(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, pair) == 0);
	assert(mosaic_same_peer_process(-1, pair[0]) < 0);
	int fd = mosaic_same_peer_process(pair[0], pair[1]);
	if (fd < 0) return 77; /* platform does not support verified peer identity */
	struct pollfd f = {.fd = fd, .events = POLLIN};
	assert(poll(&f, 1, 0) == 0);
	close(fd);

	/* A second legitimate program owned by the same UID is a different
	 * process. Linux autobind gives this fixture a private unnamed address. */
	int listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	assert(listener >= 0);
	struct sockaddr_un addr = {.sun_family = AF_UNIX};
	assert(bind(listener, (struct sockaddr *)&addr, sizeof(addr.sun_family)) == 0);
	socklen_t n = sizeof(addr);
	assert(getsockname(listener, (struct sockaddr *)&addr, &n) == 0);
	assert(listen(listener, 1) == 0);
	pid_t child = fork();
	assert(child >= 0);
	if (!child) {
		close(listener);
		int sock = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
		assert(sock >= 0 && connect(sock, (struct sockaddr *)&addr, n) == 0);
		char c;
		assert(read(sock, &c, 1) == 0);
		close(sock);
		_exit(0);
	}
	int sibling = accept(listener, NULL, NULL);
	assert(sibling >= 0);
	assert(mosaic_same_peer_process(pair[0], sibling) < 0);
	close(sibling);
	close(listener);
	close(pair[0]);
	close(pair[1]);
	int status;
	assert(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0);
	return 0;
}
