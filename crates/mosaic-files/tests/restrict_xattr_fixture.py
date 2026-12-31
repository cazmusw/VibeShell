"""Narrowly restrict one synthetic child further: fail lsetxattr, leave reads intact."""
import ctypes
import errno
import os
import sys


def main():
    lib = ctypes.CDLL("libseccomp.so.2")
    lib.seccomp_init.argtypes = [ctypes.c_uint32]
    lib.seccomp_init.restype = ctypes.c_void_p
    lib.seccomp_syscall_resolve_name.argtypes = [ctypes.c_char_p]
    lib.seccomp_rule_add.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int, ctypes.c_uint]
    lib.seccomp_load.argtypes = [ctypes.c_void_p]
    lib.seccomp_release.argtypes = [ctypes.c_void_p]
    ctx = lib.seccomp_init(0x7fff0000)  # SCMP_ACT_ALLOW
    if not ctx:
        raise RuntimeError("failed to allocate fixture filter")
    try:
        nr = lib.seccomp_syscall_resolve_name(b"lsetxattr")
        if nr < 0 or lib.seccomp_rule_add(ctx, 0x50000 | errno.EOPNOTSUPP, nr, 0) != 0:
            raise RuntimeError("failed to add fixture write refusal")
        if lib.seccomp_load(ctx) != 0:
            raise RuntimeError("failed to install fixture write refusal")
    finally:
        lib.seccomp_release(ctx)
    os.execv(sys.argv[1], sys.argv[1:])


if __name__ == "__main__":
    main()
