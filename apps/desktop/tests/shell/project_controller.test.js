import test from "node:test";
import assert from "node:assert/strict";
import {
  projectListModel,
  relocationModel,
  reconnectListModel,
  projectIntent,
} from "../../src/shell/project_controller.js";

test("project list model keeps stable ids and counts", () => {
  const rows = projectListModel({
    projects: [
      { projectId: "j1", displayName: "A", memberCount: 2, hasRoot: true, lastOpened: 9 },
      { projectId: "j2", displayName: "B", memberCount: 1 },
    ],
  });
  assert.deepEqual(rows.map((r) => r.projectId), ["j1", "j2"]);
  assert.equal(rows[0].memberCount, 2);
  assert.equal(rows[1].hasRoot, false);
});

test("relocation model only confirms matched members", () => {
  const model = relocationModel({
    projectId: "j1",
    root: "/tmp/new",
    matches: [
      { memberId: "m1", outcome: "match" },
      { memberId: "m2", outcome: "mismatch" },
      { memberId: "m3", outcome: "no_candidate" },
    ],
  });
  assert.deepEqual(model.matchedIds, ["m1"]);
  assert.equal(model.rows.length, 3);
});

test("reconnect list and stale intent guard", () => {
  const rows = reconnectListModel({ sources: [{ sha256: "aa", fileName: "a.png", oldLocation: "/x" }] });
  assert.equal(rows[0].sha256, "aa");
  assert.equal(projectIntent(3, 2), 3);
  assert.equal(projectIntent(3, 5), 5);
});
