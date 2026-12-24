# Windows Packaging & Verification Checklist

## Layout
- `multiconnect-desktop.exe` (x86_64 MSVC release binary)
- Bundled `opus.dll` and GStreamer runtime DLLs (when host local-movie playback is enabled)
- `README-packaging.md` and `SHA256SUMS.txt`

## Clean-Machine Verification Checklist
1. Verify on Windows 10 22H2 / Windows 11 x64 without Rust or MSYS2 installed.
2. Confirm Windows Defender Firewall prompts cleanly for private/local network UDP (QUIC) and mDNS.
3. Verify `Open a movie` plays a local MP4 with audio + subtitles without missing DLL errors.
4. Verify `Share what I'm watching` captures desktop/browser audio (Windows 10 build 20348+ for process-tree isolation, or whole-output fallback on older builds).
5. Verify `Join as speaker` connects to a LAN host via 8-digit code and plays synchronized audio.
