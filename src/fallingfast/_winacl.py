"""Windows: can anyone but this user and the system change a file or folder?

The counterpart of the owner and mode bits that Linux and macOS have. Whoever
could replace a program we start could run code as this user, so an answer that
cannot be read counts as "yes".
"""

from __future__ import annotations

import sys
from collections.abc import Iterable
from pathlib import Path

# They can already do anything on this computer.
_SYSTEM = {
    "S-1-5-18",  # SYSTEM
    "S-1-5-32-544",  # Administrators
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",  # TrustedInstaller
}
# One permission of a sandboxed app (its own, by a hash). Windows lets such an
# app in only where the user who runs it may go too, so it opens nothing to
# anyone else. Apps of the user add these to folders like %APPDATA%.
_APP_PERMISSION = "S-1-15-3-"
_OWNER_RIGHTS = "S-1-3-4"  # whoever owns it, and the owner is checked
# Write or add a file, append or add a folder, delete what is inside, delete,
# change the rights, take ownership, and the two generic rights that hold these.
_CHANGES = 0x2 | 0x4 | 0x40 | 0x10000 | 0x40000 | 0x80000 | 0x40000000 | 0x10000000
_INHERIT_ONLY = 0x08  # counts for what is inside, not for the thing itself
_ALLOWED, _ALLOWED_CALLBACK = 0, 9
_DENIED = {1, 6, 10, 12}

Entry = tuple[int, int, int, str]  # (type, flags, rights, who)


def only_ours(owner: str, entries: Iterable[Entry] | None, me: str) -> bool:
    """Whether nobody outside `me` and the system may change it. `entries` is
    None when it has no access list, which lets everyone in."""
    trusted = _SYSTEM | {me}
    if not me or owner not in trusted or entries is None:
        return False
    for kind, flags, rights, who in entries:
        if flags & _INHERIT_ONLY or kind in _DENIED:
            continue
        if kind not in (_ALLOWED, _ALLOWED_CALLBACK):
            return False  # a kind we do not read
        if rights & _CHANGES and who not in trusted | {_OWNER_RIGHTS} and not who.startswith(_APP_PERMISSION):
            return False
    return True


def safe(path: Path) -> bool:
    """`only_ours` for a real path; False when Windows does not tell."""
    if sys.platform != "win32":
        return False
    try:
        owner, entries = _read(str(path))
        return only_ours(owner, entries, _me())
    except OSError:
        return False


if sys.platform == "win32":
    import ctypes
    from ctypes import wintypes as w

    _adv = ctypes.WinDLL("advapi32", use_last_error=True)
    _k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _P = ctypes.c_void_p
    _adv.GetNamedSecurityInfoW.argtypes = [w.LPCWSTR, ctypes.c_int, w.DWORD, *[ctypes.POINTER(_P)] * 5]
    _adv.GetNamedSecurityInfoW.restype = w.DWORD
    _adv.GetAce.argtypes = [_P, w.DWORD, ctypes.POINTER(_P)]
    _adv.ConvertSidToStringSidW.argtypes = [_P, ctypes.POINTER(_P)]
    _adv.OpenProcessToken.argtypes = [w.HANDLE, w.DWORD, ctypes.POINTER(w.HANDLE)]
    _adv.GetTokenInformation.argtypes = [w.HANDLE, ctypes.c_int, _P, w.DWORD, ctypes.POINTER(w.DWORD)]
    _k32.GetCurrentProcess.restype = w.HANDLE
    _k32.CloseHandle.argtypes = [w.HANDLE]
    _k32.LocalFree.argtypes = [_P]
    _k32.LocalFree.restype = _P

    def _check(ok: int) -> None:
        if not ok:
            raise ctypes.WinError(ctypes.get_last_error())

    def _sid(sid: int | None) -> str:
        text = _P()
        _check(_adv.ConvertSidToStringSidW(sid, ctypes.byref(text)))
        try:
            return ctypes.wstring_at(text.value or 0)
        finally:
            _k32.LocalFree(text)

    def _read(path: str) -> tuple[str, list[Entry] | None]:
        owner, dacl, descriptor = _P(), _P(), _P()
        # 1: a file or folder. 1 | 4: its owner and its access list.
        failed = _adv.GetNamedSecurityInfoW(
            path, 1, 1 | 4, ctypes.byref(owner), None, ctypes.byref(dacl), None, ctypes.byref(descriptor)
        )
        if failed:
            raise ctypes.WinError(failed)
        try:
            who = _sid(owner.value)
            if not dacl.value:
                return who, None
            entries: list[Entry] = []
            for i in range(ctypes.c_ushort.from_address(dacl.value + 4).value):
                ace = _P()
                _check(_adv.GetAce(dacl, i, ctypes.byref(ace)))
                at = ace.value or 0
                kind, flags = ctypes.c_ubyte.from_address(at).value, ctypes.c_ubyte.from_address(at + 1).value
                rights = ctypes.c_uint32.from_address(at + 4).value
                known = kind in (_ALLOWED, _ALLOWED_CALLBACK)  # only these are sure to name who at 8
                entries.append((kind, flags, rights, _sid(at + 8) if known else ""))
            return who, entries
        finally:
            _k32.LocalFree(descriptor)

    def _me() -> str:
        token, size = w.HANDLE(), w.DWORD()
        _check(_adv.OpenProcessToken(_k32.GetCurrentProcess(), 0x8, ctypes.byref(token)))
        try:
            _adv.GetTokenInformation(token, 1, None, 0, ctypes.byref(size))
            user = ctypes.create_string_buffer(size.value)
            _check(_adv.GetTokenInformation(token, 1, user, size, ctypes.byref(size)))
            return _sid(_P.from_buffer(user).value)
        finally:
            _k32.CloseHandle(token)
