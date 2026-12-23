const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const jsonMerge = require("./json-merge.cjs");
require("../../scripts/lib/scratch-git.mjs");

const REPO = path.resolve(__dirname, "..", "..");

test("keys both sides added to one map merge, in sorted order when the file is sorted", () => {
  const base = { not_applicable: { a: "1", c: "3" } };
  const ours = { not_applicable: { a: "1", b: "2", c: "3" } };
  const theirs = { not_applicable: { a: "1", c: "3", d: "4" } };
  assert.deepEqual(Object.keys(jsonMerge.merge(base, ours, theirs).not_applicable), ["a", "b", "c", "d"]);
});

test("an unsorted map keeps our order and appends their new keys", () => {
  const merged = jsonMerge.merge({ z: 1, a: 1 }, { z: 1, a: 1, m: 2 }, { z: 1, a: 1, b: 3 });
  assert.deepEqual(Object.keys(merged), ["z", "a", "m", "b"]);
});

test("the same key set to two different values is a conflict", () => {
  assert.throws(() => jsonMerge.merge({ a: "1" }, { a: "2" }, { a: "3" }), jsonMerge.Conflict);
  assert.throws(() => jsonMerge.merge({}, { a: "2" }, { a: "3" }), jsonMerge.Conflict);
});

test("the same key added with the same value merges", () => {
  assert.deepEqual(jsonMerge.merge({}, { a: "2" }, { a: "2" }), { a: "2" });
});

test("a removal merges unless the other side changed what was removed", () => {
  assert.deepEqual(jsonMerge.merge({ a: 1, b: 2 }, { a: 1 }, { a: 1, b: 2, c: 3 }), { a: 1, c: 3 });
  assert.throws(() => jsonMerge.merge({ a: 1, b: 2 }, { a: 1 }, { a: 1, b: 5 }), jsonMerge.Conflict);
});

test("items both sides inserted into a list keep their places", () => {
  const base = ["a", "b", "c"];
  assert.deepEqual(jsonMerge.merge(base, ["a", "x", "b", "c"], ["a", "b", "c", "y"]), ["a", "x", "b", "c", "y"]);
  assert.deepEqual(jsonMerge.merge(base, ["a", "b", "x", "c"], ["a", "b", "y", "c"]), ["a", "b", "x", "y", "c"]);
  assert.deepEqual(jsonMerge.merge(base, ["a", "b", "c", "x"], ["a", "b", "c", "x"]), ["a", "b", "c", "x"]);
});

test("the same item inserted at one place by both sides lands once", () => {
  const row = { file: "f.ts", source: "page" };
  assert.deepEqual(jsonMerge.merge([], [row, { file: "g" }], [row]), [row, { file: "g" }]);
});

test("a list item both sides changed is a conflict; changes to different items merge like lines in git", () => {
  assert.deepEqual(jsonMerge.merge(["a", "b"], ["b", "a"], ["a", "b", "c"]), ["b", "a", "c"]);
  assert.throws(() => jsonMerge.merge(["a", "b"], ["A", "b"], ["a2", "b"]), jsonMerge.Conflict);
  assert.throws(() => jsonMerge.merge([{ f: 1 }], [{ f: 2 }], [{ f: 1 }, { f: 3 }]), jsonMerge.Conflict);
});

test("a type change on one side against an edit on the other is a conflict", () => {
  assert.throws(() => jsonMerge.merge({ a: [1] }, { a: { x: 1 } }, { a: [1, 2] }), jsonMerge.Conflict);
});

test("text merges keep the file's indent and final newline, and reject invalid JSON", () => {
  const base = '{\n "a": {\n  "x": "1"\n }\n}\n';
  const ours = '{\n "a": {\n  "x": "1",\n  "y": "2"\n }\n}\n';
  const theirs = '{\n "a": {\n  "w": "0",\n  "x": "1"\n }\n}\n';
  assert.equal(jsonMerge.mergeTexts(base, ours, theirs), '{\n "a": {\n  "w": "0",\n  "x": "1",\n  "y": "2"\n }\n}\n');
  assert.throws(() => jsonMerge.mergeTexts(base, "{", theirs), jsonMerge.Conflict);
});

test("a file added on both sides merges from an empty ancestor", () => {
  assert.equal(jsonMerge.mergeTexts("", '{\n  "a": 1\n}\n', '{\n  "b": 2\n}\n'), '{\n  "a": 1,\n  "b": 2\n}\n');
});

function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}

test("as a git merge driver it resolves added keys and leaves a real conflict in place", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "json-merge-"));
  try {
    git(dir, "init", "-q", "-b", "main");
    git(dir, "config", "user.email", "t@example.com");
    git(dir, "config", "user.name", "t");
    git(dir, "config", "merge.ardia-json.driver", `node ${path.join(__dirname, "json-merge.cjs")} %O %A %B %P`);
    fs.writeFileSync(path.join(dir, ".git", "info", "attributes"), "fields.json merge=ardia-json\n");
    const write = (text) => fs.writeFileSync(path.join(dir, "fields.json"), text);
    write('{\n "a": "1",\n "c": "3"\n}\n');
    git(dir, "add", ".");
    git(dir, "commit", "-q", "-m", "base");
    git(dir, "checkout", "-q", "-b", "pr");
    write('{\n "a": "1",\n "b": "2",\n "c": "3"\n}\n');
    git(dir, "commit", "-q", "-am", "pr");
    git(dir, "checkout", "-q", "main");
    write('{\n "a": "1",\n "c": "3",\n "d": "4"\n}\n');
    git(dir, "commit", "-q", "-am", "main");
    git(dir, "checkout", "-q", "pr");
    git(dir, "merge", "-q", "--no-edit", "main");
    assert.equal(fs.readFileSync(path.join(dir, "fields.json"), "utf8"), '{\n "a": "1",\n "b": "2",\n "c": "3",\n "d": "4"\n}\n');

    write('{\n "a": "PR",\n "b": "2",\n "c": "3",\n "d": "4"\n}\n');
    git(dir, "commit", "-q", "-am", "pr edit");
    git(dir, "checkout", "-q", "main");
    write('{\n "a": "MAIN",\n "c": "3",\n "d": "4"\n}\n');
    git(dir, "commit", "-q", "-am", "main edit");
    git(dir, "checkout", "-q", "pr");
    assert.throws(() => git(dir, "merge", "-q", "--no-edit", "main"));
    assert.match(git(dir, "diff", "--name-only", "--diff-filter=U"), /fields\.json/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("every merged file exists and parses as JSON", () => {
  for (const file of jsonMerge.MERGED_FILES) JSON.parse(fs.readFileSync(path.join(REPO, file), "utf8"));
});

test("insertions merge as a multiset union, so a second copy is never dropped", () => {
  assert.deepEqual(jsonMerge.merge([], ["x"], ["x", "x"]), ["x", "x"]);
  assert.deepEqual(jsonMerge.merge([], ["x", "x"], ["x"]), ["x", "x"]);
  assert.deepEqual(jsonMerge.merge([], ["x", "x"], ["x", "x"]), ["x", "x"]);
  assert.throws(() => jsonMerge.merge([], ["x", "y"], ["x", "z"]), jsonMerge.Conflict);
});

test("items with a unique identity merge by it, and two different items sharing one are a conflict", () => {
  const base = { groups: [{ title: "A", items: [] }] };
  assert.deepEqual(jsonMerge.merge(base, { groups: [...base.groups, { title: "B", items: ["1"] }] }, { groups: [...base.groups, { title: "B", items: ["2"] }] }), { groups: [{ title: "A", items: [] }, { title: "B", items: ["1", "2"] }] });
  assert.throws(() => jsonMerge.merge(base, { groups: [{ title: "A", items: [], note: "x" }] }, { groups: [{ title: "A", items: [], note: "y" }] }), jsonMerge.Conflict);
  assert.throws(() => jsonMerge.merge({ rows: [{ file: "a", s: 1 }] }, { rows: [{ file: "a", s: 1 }, { file: "b", s: 1 }] }, { rows: [{ file: "a", s: 1 }, { file: "a", s: 2 }] }), jsonMerge.Conflict);
  assert.deepEqual(jsonMerge.merge({ rows: [] }, { rows: [{ file: "a" }] }, { rows: [{ file: "b" }] }), { rows: [{ file: "a" }, { file: "b" }] });
});

test("a __proto__ key stays an ordinary key", () => {
  const text = jsonMerge.mergeTexts('{\n "a": 1\n}\n', '{\n "a": 1,\n "__proto__": {"x": 1}\n}\n', '{\n "a": 1,\n "b": 2\n}\n');
  assert.deepEqual(Object.keys(JSON.parse(text)), ["a", "__proto__", "b"]);
  assert.equal(Object.getPrototypeOf(JSON.parse(text)), Object.prototype);
});

test("one side rewording an item while the other adds one, in a keyed group, merges both (whats_sent.json, #5652)", () => {
  const base = { groups: [{ title: "Usage", items: ["tabs", "drags: short", "frames"] }, { title: "Other", items: [] }], local: ["x"] };
  const ours = { groups: [{ title: "Usage", items: ["tabs", "drags: longer wording", "frames"] }, { title: "Other", items: [] }], local: ["x"] };
  const theirs = { groups: [{ title: "Usage", items: ["tabs", "drags: short", "frames", "moved tabs"] }, { title: "Other", items: ["new"] }], local: ["x", "y"] };
  assert.deepEqual(jsonMerge.merge(base, ours, theirs), { groups: [{ title: "Usage", items: ["tabs", "drags: longer wording", "frames", "moved tabs"] }, { title: "Other", items: ["new"] }], local: ["x", "y"] });
});

test("a group one side removed and the other changed is a conflict, one only removed merges", () => {
  const base = { groups: [{ title: "A", items: ["1"] }, { title: "B", items: [] }] };
  assert.throws(() => jsonMerge.merge(base, { groups: [{ title: "B", items: [] }] }, { groups: [{ title: "A", items: ["1", "2"] }, { title: "B", items: [] }] }), jsonMerge.Conflict);
  assert.deepEqual(jsonMerge.merge(base, { groups: [{ title: "B", items: [] }] }, { groups: [{ title: "A", items: ["1"] }, { title: "B", items: ["z"] }] }), { groups: [{ title: "B", items: ["z"] }] });
});

test("a move on one side is kept beside an edit on the other, and two different moves are a conflict", () => {
  const base = { groups: [{ title: "A", items: ["1"] }, { title: "B", items: [] }, { title: "C", items: [] }] };
  const edited = { groups: [{ title: "A", items: ["1", "2"] }, { title: "B", items: [] }, { title: "C", items: [] }] };
  const moved = { groups: [{ title: "B", items: [] }, { title: "A", items: ["1"] }, { title: "C", items: [] }] };
  const expected = { groups: [{ title: "B", items: [] }, { title: "A", items: ["1", "2"] }, { title: "C", items: [] }] };
  assert.deepEqual(jsonMerge.merge(base, edited, moved), expected);
  assert.deepEqual(jsonMerge.merge(base, moved, edited), expected);
  const otherMove = { groups: [{ title: "A", items: ["1"] }, { title: "C", items: [] }, { title: "B", items: [] }] };
  assert.throws(() => jsonMerge.merge(base, moved, otherMove), jsonMerge.Conflict);
});

test("the same items inserted in opposite orders are a conflict", () => {
  assert.throws(() => jsonMerge.merge([], ["x", "y"], ["y", "x"]), jsonMerge.Conflict);
});
