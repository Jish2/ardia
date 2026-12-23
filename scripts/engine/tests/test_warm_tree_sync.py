#!/usr/bin/env python3
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

REPO = pathlib.Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / 'scripts/lib'))
from scratch_git import SCRATCH_GIT_CONFIG  # noqa: E402

OLD_LAYER = '''#!/usr/bin/env bash
set -euo pipefail
src=$CHROMIUM_SRC
mkdir -p "$src/ardia"
printf 'owned\\n' > "$src/ardia/owned.h"
python3 - "$src/hooked.cc" <<'PY'
import sys
path = sys.argv[1]
text = open(path).read()
if "g_hook(url)" not in text:
    open(path, "w").write(text.replace("  Run(url);\\n", "  if (!g_hook(url)) Run(url);\\n"))
PY
'''

NEW_LAYER = '''#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in
  --paths) printf '%s\\n' chrome/browser/ardia/; cat "$here/generated.list"; exit 0 ;;
esac
src=$CHROMIUM_SRC
mkdir -p "$src/chrome/browser/ardia"
rsync -r --delete --checksum "$here/src/chrome/browser/ardia/" "$src/chrome/browser/ardia/"
while read -r rel; do
  [[ -n "$rel" ]] || continue
  mkdir -p "$(dirname "$src/$rel")"
  printf 'generated %s\\n' "$rel" > "$src/$rel"
done < "$here/generated.list"
'''

HOOK_PATCH = '''--- a/hooked.cc
+++ b/hooked.cc
@@ -1,3 +1,3 @@
 void Open(const char* url, bool gesture) {
-  Run(url);
+  if (!g_hook(url, gesture)) Run(url);
 }
'''

STEADY_PATCH = '''--- a/steady.cc
+++ b/steady.cc
@@ -1 +1 @@
-steady
+steady, patched
'''


def clean_git_env(**extra):
    env = {name: value for name, value in os.environ.items()
           if not name.startswith(('AC_', 'CHROMIUM_SRC', 'GIT_'))}
    env.update(GIT_CONFIG_GLOBAL=SCRATCH_GIT_CONFIG, **extra)
    return env


class WarmTreeSyncTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(os.path.realpath(self.temp.name))

    def tearDown(self):
        self.temp.cleanup()

    def make_repo(self, name, platform, layer, hook_patch):
        repo = self.root / name
        build = repo / 'engine/patches/build'
        build.mkdir(parents=True)
        shutil.copy2(REPO / 'engine/patches/series.py', repo / 'engine/patches/series.py')
        for mod in ('env.sh', 'step-guard.sh', 'pathguard.py', 'target_config.py', 'apply-chromium-patches.sh'):
            shutil.copy2(REPO / 'engine/patches/build' / mod, build / mod)
        guard = build / 'pathguard.py'
        guard.write_text(guard.read_text().replace(
            "return os.path.realpath(os.path.join(pwd.getpwuid(os.getuid()).pw_dir, 'chromium-build'))",
            f'return {str(self.root / "protected-unused")!r}'))
        game = build / 'game-resource.sh'
        game.write_text('#!/usr/bin/env bash\nexit 0\n')
        game.chmod(0o755)
        ci = repo / 'scripts/engine/ci'
        ci.mkdir(parents=True)
        for mod in ('sync_tree.py', 'series_inventory.py'):
            shutil.copy2(REPO / 'scripts/engine/ci' / mod, ci / mod)
        (repo / 'engine/patches/steady.patch').write_text(STEADY_PATCH)
        lines = [f'chromium steady.patch {platform}']
        if hook_patch:
            (repo / 'engine/patches/hook.patch').write_text(HOOK_PATCH)
            lines.append('chromium hook.patch')
        lines.append(f'layer engine/core {platform}')
        (repo / 'engine/patches/series').write_text('\n'.join(lines) + '\n')
        core = repo / 'engine/core'
        if layer is NEW_LAYER:
            (core / 'src/chrome/browser/ardia').mkdir(parents=True)
            (core / 'src/chrome/browser/ardia/kept.cc').write_text('kept\n')
            (core / 'generated.list').write_text('')
        else:
            (core / 'src/ardia').mkdir(parents=True)
        (core / 'apply.sh').write_text(layer)
        (core / 'apply.sh').chmod(0o755)
        return repo

    def make_tree(self):
        cb = self.root / 'build'
        tree = cb / 'chromium_git/chromium/src'
        tree.mkdir(parents=True)
        (tree / 'hooked.cc').write_text('void Open(const char* url, bool gesture) {\n  Run(url);\n}\n')
        (tree / 'steady.cc').write_text('steady\n')
        (tree / 'chrome/browser').mkdir(parents=True)
        (tree / 'chrome/browser/BUILD.gn').write_text('chromium\n')
        git = clean_git_env(GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='t',
                            GIT_AUTHOR_EMAIL='t@e', GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@e',
                            GIT_CEILING_DIRECTORIES=str(self.root))
        for args in (('init', '-q'), ('add', '-A'), ('commit', '-q', '-m', 'chromium')):
            subprocess.run(['git', '-C', str(tree), *args], env=git, check=True, capture_output=True)
        (self.root / 'locks').mkdir(exist_ok=True)
        return cb, tree

    def base_for(self, cb, platform, cpu):
        return cb / ('series-base' if (platform, cpu) == ('mac', 'arm64') else f'series-base-{platform}-{cpu}')

    def run_step_four(self, repo, cb, platform, cpu):
        env = clean_git_env(AC_CHROMIUM_BUILD=str(cb), AC_LOCK_ROOT=str(self.root / 'locks'),
                            AC_TARGET_OS=platform, AC_TARGET_CPU=cpu, GIT_CEILING_DIRECTORIES=str(self.root))
        return subprocess.run([str(REPO / 'scripts/agent/locked'), 'chromium', '--wait', '60', '--',
                               str(repo / 'engine/patches/build/apply-chromium-patches.sh'), '--apply'],
                              env=env, capture_output=True, text=True, timeout=300)

    def run_sync(self, repo, tree, base, platform, cpu, *extra):
        env = clean_git_env(GIT_CEILING_DIRECTORIES=str(self.root))
        return subprocess.run([sys.executable, '-I', str(repo / 'scripts/engine/ci/sync_tree.py'),
                               '--src', str(tree), '--base', str(base), '--platform', platform, '--cpu', cpu, *extra],
                              env=env, capture_output=True, text=True, timeout=300)

    def test_hook_moved_from_apply_sh_into_patch_on_mac_and_linux(self):
        for platform, cpu in (('mac', 'arm64'), ('linux', 'x64')):
            with self.subTest(platform=platform):
                self.tearDown()
                self.setUp()
                cb, tree = self.make_tree()
                base = self.base_for(cb, platform, cpu)
                old = self.make_repo('old', platform, OLD_LAYER, hook_patch=False)
                new = self.make_repo('new', platform, NEW_LAYER, hook_patch=True)
                self.assertEqual(self.run_step_four(old, cb, platform, cpu).returncode, 0)
                self.assertIn('  if (!g_hook(url)) Run(url);\n', (tree / 'hooked.cc').read_text())
                past = time.time() - 3600
                os.utime(tree / 'steady.cc', (past, past))
                env = clean_git_env(CHROMIUM_SRC=str(tree), AC_SERIES_BASE=str(base), AC_TARGET_OS=platform,
                                    AC_TARGET_CPU=cpu, AC_CHROMIUM_BUILD=str(cb), GIT_CEILING_DIRECTORIES=str(self.root))
                applied = subprocess.run([sys.executable, str(new / 'engine/patches/series.py'), 'apply',
                                          '--platform', platform, '--cpu', cpu], env=env, capture_output=True, text=True)
                self.assertNotEqual(applied.returncode, 0)
                synced = self.run_sync(new, tree, base, platform, cpu)
                self.assertEqual(synced.returncode, 0, synced.stdout + synced.stderr)
                self.assertEqual((tree / 'hooked.cc').read_text(),
                                 'void Open(const char* url, bool gesture) {\n  if (!g_hook(url, gesture)) Run(url);\n}\n')
                self.assertAlmostEqual((tree / 'steady.cc').stat().st_mtime, past, delta=1)

    def test_fresh_tree_gets_whole_series_via_step_four(self):
        for platform, cpu in (('mac', 'arm64'), ('linux', 'x64')):
            with self.subTest(platform=platform):
                self.tearDown()
                self.setUp()
                cb, tree = self.make_tree()
                repo = self.make_repo('repo', platform, NEW_LAYER, hook_patch=True)
                result = self.run_step_four(repo, cb, platform, cpu)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual((tree / 'steady.cc').read_text(), 'steady, patched\n')
                self.assertEqual((tree / 'chrome/browser/ardia/kept.cc').read_text(), 'kept\n')
                self.assertIn('g_hook(url, gesture)', (tree / 'hooked.cc').read_text())

    def test_generated_layer_file_and_dropped_subdir_are_removed_not_restored(self):
        cb, tree = self.make_tree()
        base = self.base_for(cb, 'linux', 'x64')
        repo = self.make_repo('repo', 'linux', NEW_LAYER, hook_patch=True)
        (repo / 'engine/core/src/chrome/browser/ardia/old/sub.json').parent.mkdir(parents=True)
        (repo / 'engine/core/src/chrome/browser/ardia/old/sub.json').write_text('1\n')
        (repo / 'engine/core/generated.list').write_text('ardia/core/page_script.js\n')
        self.assertEqual(self.run_step_four(repo, cb, 'linux', 'x64').returncode, 0)
        self.assertFalse((base / 'ardia/core/page_script.js').exists())
        stale = base / 'ardia/core/page_script.js'
        stale.parent.mkdir(parents=True)
        stale.write_text('stale\n')
        shutil.rmtree(repo / 'engine/core/src/chrome/browser/ardia/old')
        (repo / 'engine/core/generated.list').write_text('')
        synced = self.run_sync(repo, tree, base, 'linux', 'x64')
        self.assertEqual(synced.returncode, 0, synced.stdout + synced.stderr)
        self.assertFalse((tree / 'ardia/core/page_script.js').exists())
        self.assertFalse((tree / 'ardia').exists())
        self.assertFalse((tree / 'chrome/browser/ardia/old').exists())
        self.assertFalse(stale.exists())

    def test_missing_base_target_marker_is_refused_without_writing_base(self):
        cb, tree = self.make_tree()
        repo = self.make_repo('repo', 'mac', NEW_LAYER, hook_patch=True)
        missing_base = cb / 'series-base-mac-x64'
        res = self.run_sync(repo, tree, missing_base, 'mac', 'x64')
        self.assertNotEqual(res.returncode, 0)
        self.assertIn('.ardia-series-target', res.stdout + res.stderr)
        self.assertFalse(missing_base.exists())
        (tree / 'out/Release_GN_x64').mkdir(parents=True)
        env = clean_git_env(CHROMIUM_SRC=str(tree), AC_TARGET_CPU='x64', AC_LOCK_ROOT=str(self.root / 'locks'))
        eb = subprocess.run([str(REPO / 'scripts/agent/engine-build'), '--wait', '60'],
                            env=env, capture_output=True, text=True, timeout=300)
        self.assertNotEqual(eb.returncode, 0)
        self.assertIn('.ardia-series-target', eb.stdout + eb.stderr)
        self.assertFalse(missing_base.exists())

    def test_engine_build_warm_path_backs_up_overwritten_files(self):
        build_script = (REPO / 'scripts/agent/engine-build').read_text()
        self.assertIn('scripts/engine/ci/sync_tree.py', build_script)
        self.assertIn('--backup-dir "$build_root/sync-backup"', build_script)
        cb, tree = self.make_tree()
        base = self.base_for(cb, 'mac', 'arm64')
        repo = self.make_repo('repo', 'mac', NEW_LAYER, hook_patch=True)
        self.assertEqual(self.run_step_four(repo, cb, 'mac', 'arm64').returncode, 0)
        (tree / 'steady.cc').write_text('hand edit in live tree\n')
        backup_root = cb / 'sync-backup'
        synced = self.run_sync(repo, tree, base, 'mac', 'arm64', '--backup-dir', str(backup_root))
        self.assertEqual(synced.returncode, 0, synced.stdout + synced.stderr)
        self.assertEqual((tree / 'steady.cc').read_text(), 'steady, patched\n')
        self.assertIn(str(backup_root), synced.stderr)
        runs = list(backup_root.iterdir())
        self.assertEqual(len(runs), 1)
        self.assertEqual((runs[0] / 'steady.cc').read_text(), 'hand edit in live tree\n')
        noop = self.run_sync(repo, tree, base, 'mac', 'arm64', '--backup-dir', str(backup_root))
        self.assertEqual(noop.returncode, 0)
        self.assertEqual(len(list(backup_root.iterdir())), 1)

    def test_overlap_and_symlink_out_are_refused(self):
        cb, tree = self.make_tree()
        repo = self.make_repo('repo', 'mac', NEW_LAYER, hook_patch=True)
        self.assertEqual(self.run_step_four(repo, cb, 'mac', 'arm64').returncode, 0)
        for bad_base in (tree, tree / 'nested-base', tree.parent):
            res = self.run_sync(repo, tree, bad_base, 'mac', 'arm64', '--preflight')
            self.assertNotEqual(res.returncode, 0, bad_base)
        elsewhere = self.root / 'elsewhere'
        elsewhere.mkdir()
        (elsewhere / 'theirs.cc').write_text('theirs\n')
        shutil.rmtree(tree / 'chrome/browser/ardia')
        (tree / 'chrome/browser/ardia').symlink_to(elsewhere)
        refused = self.run_step_four(repo, cb, 'mac', 'arm64')
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn('symlink out of', refused.stdout + refused.stderr)
        self.assertEqual([p.name for p in elsewhere.iterdir()], ['theirs.cc'])
        (tree / 'out/Release_GN_arm64').mkdir(parents=True)
        base = self.base_for(cb, 'mac', 'arm64')
        (base / '.ardia-series-target').write_text(json.dumps({'platform': 'mac', 'cpu': 'arm64'}) + '\n')
        env = clean_git_env(CHROMIUM_SRC=str(tree), AC_SERIES_BASE=str(base), AC_LOCK_ROOT=str(self.root / 'locks'))
        eb = subprocess.run([str(REPO / 'scripts/agent/engine-build'), '--wait', '60'],
                            env=env, capture_output=True, text=True, timeout=300)
        self.assertNotEqual(eb.returncode, 0)
        self.assertIn('symlink out of', eb.stdout + eb.stderr)
        self.assertEqual([p.name for p in elsewhere.iterdir()], ['theirs.cc'])


if __name__ == '__main__':
    unittest.main()
