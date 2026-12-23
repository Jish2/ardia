import re
import subprocess
import sys

before, fix, log = sys.argv[1:]
places = ["third_party/gpui/gpui_linux/src", "third_party/gpui/gpui_wgpu/src"]


def git(*arguments):
    return subprocess.run(["git", *arguments], check=True, capture_output=True, text=True).stdout


files = git("diff", "--name-only", before, fix, "--", *places).split()
if moved := git("diff", "--name-only", fix, "HEAD", "--", *files):
    sys.exit(f"main changed the same files, so the line numbers don't fit: {moved}")
diff = git("diff", "-U0", before, fix, "--", *files)
changed, name = {}, None
for line in diff.splitlines():
    if line.startswith("+++ "):
        name = line[6:]
    elif hunk := re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line):
        start, count = int(hunk[1]), int(hunk[2] or 1)
        changed.setdefault(name, set()).update(range(start, start + count))
total = sum(map(len, changed.values()))
if total < 100:
    sys.exit(f"only {total} changed lines found, so nothing was checked")
messages, title = [], ""
for line in open(log, encoding="utf8", errors="replace"):
    if re.match(r"(warning|error)", line):
        title = line.strip()
    elif place := re.match(r"\s*--> ([^:]+):(\d+):", line):
        if int(place[2]) in changed.get(place[1], ()):
            messages.append(f"{place[1]}:{place[2]} {title}")
print(f"{len(messages)} messages in {total} changed lines of {len(changed)} files", *messages, sep="\n  ")
sys.exit(1 if messages else 0)
