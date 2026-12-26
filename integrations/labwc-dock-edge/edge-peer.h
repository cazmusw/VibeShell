/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MOSAIC_EDGE_PEER_H
#define MOSAIC_EDGE_PEER_H
#include <poll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>
#if defined(__linux__)
#include <linux/magic.h>
#include <sys/vfs.h>
#endif

/* SO_PEERPIDFD identifies the process at connect time, including after numeric
 * PID reuse. On Linux with pidfs, two live pidfds for the same process have
 * the same device/inode. Older anon_inode pidfds must never be compared this
 * way. Keep one fd to revoke the continuation if its original process exits. */
static inline int
mosaic_same_peer_process(int control, int owner)
{
#if defined(__linux__) && defined(SO_PEERPIDFD) && defined(PID_FS_MAGIC)
	int a = -1, b = -1;
	socklen_t n = sizeof(a);
	struct stat sa, sb;
	struct statfs fa, fb;
	if (getsockopt(control, SOL_SOCKET, SO_PEERPIDFD, &a, &n) < 0 ||
			n != sizeof(a) || a < 0) {
		goto fail;
	}
	n = sizeof(b);
	if (getsockopt(owner, SOL_SOCKET, SO_PEERPIDFD, &b, &n) < 0 ||
			n != sizeof(b) || b < 0 ||
			fstatfs(a, &fa) || fstatfs(b, &fb) ||
			fa.f_type != PID_FS_MAGIC || fb.f_type != PID_FS_MAGIC ||
			fstat(a, &sa) || fstat(b, &sb) || sa.st_dev != sb.st_dev ||
			!sa.st_ino || sa.st_ino != sb.st_ino) {
		goto fail;
	}
	struct pollfd f = {.fd = a, .events = POLLIN};
	if (poll(&f, 1, 0) != 0) {
		goto fail;
	}
	close(b);
	return a;
fail:
	if (a >= 0) close(a);
	if (b >= 0) close(b);
#else
	(void)control;
	(void)owner;
#endif
	return -1;
}
#endif
