#!/usr/bin/env python3
"""Reject APKs without Android JNI shared libraries for both supported ABIs."""
import hashlib
import struct
import sys
import zipfile
from pathlib import Path

ABIS = {"arm64-v8a": (2, 183), "armeabi-v7a": (1, 40)}


def verify(apk: Path) -> None:
    with zipfile.ZipFile(apk) as archive:
        bad = archive.testzip()
        if bad:
            raise ValueError(f"APK entry has invalid CRC: {bad}")
        if not archive.read("assets/third-party/opus-COPYING.txt").strip():
            raise ValueError("Missing non-empty Opus license notice")
        for abi, (elf_class, machine) in ABIS.items():
            path = f"lib/{abi}/libmulticonnect_android_jni.so"
            if archive.getinfo(path).file_size < (64 if elf_class == 2 else 52):
                raise ValueError(f"Truncated Android ELF shared library for {abi}")
            with archive.open(path) as library:
                elf_header = library.read(20)
            if (
                len(elf_header) != 20
                or elf_header[:4] != b"\x7fELF"
                or elf_header[4] != elf_class
                or elf_header[5] != 1
                or struct.unpack_from("<HH", elf_header, 16) != (3, machine)
            ):
                raise ValueError(f"Invalid Android ELF shared library for {abi}")
            print(f"Verified {path}")
    print(f"SHA-256: {hashlib.sha256(apk.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: verify-android-apk.py PATH_TO_APK")
    try:
        verify(Path(sys.argv[1]))
    except (OSError, ValueError, KeyError, zipfile.BadZipFile) as error:
        raise SystemExit(f"Native APK verification failed: {error}")
