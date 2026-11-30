#!/usr/bin/env python3
"""One-time promotion of exact successful v0.99.94 native QA captures."""
import hashlib
import json
import pathlib
import struct
import sys
import zipfile

root = pathlib.Path.cwd()
source = "589cb6e49bf39dd6c97a957663612b15844ad13f"
run = "46508521684"
windows = {
  "about": [
    "About",
    "561fe2b0f11a71be4f4e13eb8b1958aac2c2aa3a0cab80a499f1eb91cf31e053"
  ],
  "file-properties": [
    "File-Properties",
    "8fd754fe847b5dca30e71a6bfb2174e12ad057619d3d16b262b276da99438018"
  ],
  "files": [
    "Native-Window",
    "ad525fd7924c73a65ac7e46c31c9b712d74fbd1f178982b6e4633d05111aba7b"
  ],
  "new-connection": [
    "New-Connection",
    "ebf65332fcc576632dade5a9e9259f27362d494d1af9dcd6235d24eea23db29b"
  ],
  "settings": [
    "Preferences",
    "9a333e225b09280b586de64781e8a55985af7a21709e271b9e4e1bac62ab2ea4"
  ],
  "sites": [
    "Site-Manager",
    "e1b34ebc9aeb30b20ebf3a2f6d031a614bc77cada14498c064edeb8efba40074"
  ],
  "transfers": [
    "Transfer-Center",
    "c1050f07acb7c4781f6b183e187237a201cfb5cb21686b4a990519e17a81a741"
  ]
}
linux = {
  "files": [
    "Linux-Files-1290x852.png",
    "97c1bafc3135446042aeec0e44e3b4c7557f93bd15ccf8aba5a58fbb3c4eb1ee",
    "7faf7981ee1ca22a4967ee4db35acae3c0151258"
  ],
  "about": [
    "about/Linux-About-1290x852.png",
    "390466f8531323eb7b92e7f9b8d3648053f9c13218161c68742b9f13bef308da",
    "7405418b2c965c83176a2296558d6fc9b3cbbe46"
  ],
  "new-connection": [
    "newConnection/Linux-New-Connection-1290x852.png",
    "459a30f5c9a006a848b81611a5c46c2d8578f9a89d9fb0cae21152dc3c4bc7f5",
    "82edad322a928e32a92f1a8f05dd2c4205e88d7d"
  ],
  "settings": [
    "settings/Linux-Settings-1290x852.png",
    "0644716e452d410712a2e8fa4202fbd409d5588712ae49a061d1084e2d022b31",
    "00b6c570e5c10834776607c245a7ccc9eb5f2449"
  ],
  "sites": [
    "siteManager/Linux-Sites-1290x852.png",
    "5ee6c0d331fd95277fcebefc9e5b6a167e42902221ef9a3ed8bdf48e0656b6bc",
    "b1614154d2581a8198102e92f289a399ad97f09c"
  ],
  "sync": [
    "sync/Linux-Sync-1290x852.png",
    "581086f238a39124a396817d876dd7b92c8dae5ec5968de9a0e4bd6633885ec9",
    "dc5d5620ca2e7efffbc4ed872498b69530929cd4"
  ],
  "transfers": [
    "transferCenter/Linux-Transfers-1290x852.png",
    "bb0c82131674c5d60c67b477962040fad73e5d62cd8352fe43fa9ce1ecf6271f",
    "b281759f3b50171cee3d1427fb3a064558ba1928"
  ]
}
archives = [
    (pathlib.Path(sys.argv[1]), "bc92c8fbb320715a14f4023e7e924e246869dca9e0ea8a8376e3902266eb5611"),
    (pathlib.Path(sys.argv[2]), "ba1cb5854c8fe0fea4af59ceb2db27403918ba69e926920bb929fafa7dc888f7"),
]
def digest(data):
    return hashlib.sha256(data).hexdigest()

for archive, expected in archives:
    if digest(archive.read_bytes()) != expected:
        raise SystemExit("Unexpected QA archive digest: " + str(archive))

captures = {}
manifest = {}
def check_png(data, expected):
    if (digest(data) != expected or len(data) < 30000 or
        data[:8] != b"\x89PNG\r\n\x1a\n" or struct.unpack(">II", data[16:24]) != (1290, 852)):
        raise SystemExit("Invalid pinned native PNG")
    if data in captures.values():
        raise SystemExit("Duplicate native capture")

with zipfile.ZipFile(archives[0][0]) as z:
    for key, (label, expected) in windows.items():
        name = "GhostFTP-Windows-Preview-" + label
        data = z.read(name + ".png")
        report = z.read(name + ".txt").decode("utf-8-sig")
        check_png(data, expected)
        if not all(x in report for x in ("WindowBounds=1290x852", "Executable=", "CaptureMethod=", "ImageBytes=" + str(len(data)))):
            raise SystemExit("Invalid Windows capture report")
        path = "docs/assets/screenshots/ghostftp-native-" + key + ".png"
        captures[path] = data
        manifest[path] = expected

with zipfile.ZipFile(archives[1][0]) as z:
    for key, (name, expected, git_blob) in linux.items():
        data = z.read(name)
        check_png(data, expected)
        report = z.read(str(pathlib.PurePosixPath(name).parent / "SHA256SUMS.txt")).decode()
        if expected not in report or hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest() != git_blob:
            raise SystemExit("Invalid Linux capture report")
        captures["docs/assets/screenshots/native-linux/ghostftp-linux-" + key + ".png"] = data

readme = root / "README.md"
text = readme.read_text()
old = "Authentic Windows and Linux application screenshots from earlier versions. The current interface may differ."
new = "Authentic Windows and Linux application screenshots from Ghost FTP 0.99.94."
if new not in text and old not in text:
    raise SystemExit("Unexpected README gallery caption")
text = text.replace(old, new).replace("actions/runs/41524829466", "actions/runs/" + run).replace("01d816df5bdd3c76a8fa9c062371777cd345aa28", source).replace("native Windows 0.95.53, run 39506868388", "native Windows 0.99.94, run " + run)
for path, data in captures.items():
    (root / path).write_bytes(data)
(root / "docs/assets/screenshots/README-NATIVE-CAPTURE.json").write_text(json.dumps({
    "version": "0.99.94", "platform": "Windows", "capture_source_sha": source,
    "github_actions_run_id": run,
    "provenance": "Ghost FTP native build, real Windows WebView2 compositor QA, 1290x852",
    "images": manifest
}, indent=2) + "\n")
readme.write_text(text)
print("Promoted fourteen verified, distinct native screenshots from published v0.99.94.")
