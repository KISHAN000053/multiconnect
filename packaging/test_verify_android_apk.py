import contextlib
import importlib.util
import io
import struct
import tempfile
import unittest
import zipfile
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "verify_android_apk", Path(__file__).with_name("verify-android-apk.py")
)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def header(elf_class, machine):
    data = bytearray(64 if elf_class == 2 else 52)
    data[:6] = b"\x7fELF" + bytes([elf_class, 1])
    struct.pack_into("<HH", data, 16, 3, machine)
    return data


class ApkGateTests(unittest.TestCase):
    def check_fixture(self, arm64=True, arm32=True, wrong_arm32=False, notice=True):
        with tempfile.TemporaryDirectory() as directory:
            apk = Path(directory) / "test.apk"
            with zipfile.ZipFile(apk, "w") as zip_file:
                if notice:
                    zip_file.writestr("assets/third-party/opus-COPYING.txt", "License fixture")
                if arm64:
                    zip_file.writestr(
                        "lib/arm64-v8a/libmulticonnect_android_jni.so", header(2, 183)
                    )
                if arm32:
                    zip_file.writestr(
                        "lib/armeabi-v7a/libmulticonnect_android_jni.so",
                        header(2, 183) if wrong_arm32 else header(1, 40),
                    )
            with contextlib.redirect_stdout(io.StringIO()):
                module.verify(apk)

    def test_accepts_both_abi_headers_and_notice(self):
        self.check_fixture()

    def test_rejects_ui_only_apk(self):
        with self.assertRaises(KeyError):
            self.check_fixture(arm64=False, arm32=False)

    def test_rejects_missing_arm32(self):
        with self.assertRaises(KeyError):
            self.check_fixture(arm32=False)

    def test_rejects_wrong_architecture(self):
        with self.assertRaises(ValueError):
            self.check_fixture(wrong_arm32=True)

    def test_rejects_missing_opus_notice(self):
        with self.assertRaises(KeyError):
            self.check_fixture(notice=False)
