import atexit
import os
import pathlib
import shutil
import tempfile

FOLDER = pathlib.Path(tempfile.mkdtemp(prefix="scratch-git-"))
atexit.register(shutil.rmtree, FOLDER)

SCRATCH_GIT_CONFIG = str(FOLDER / "config")
pathlib.Path(SCRATCH_GIT_CONFIG).write_text("[maintenance]\n\tauto = false\n[gc]\n\tauto = 0\n[receive]\n\tautogc = false\n")
os.environ["GIT_CONFIG_GLOBAL"] = SCRATCH_GIT_CONFIG
