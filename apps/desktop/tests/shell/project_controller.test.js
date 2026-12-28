import test from "node:test";
import assert from "node:assert/strict";
import {
  projectListModel,
  relocationModel,
  relocationOutcomeLabel,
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
      { memberId: "m2", outcome: "mismatch", reason: "source.mismatch" },
      { memberId: "m3", outcome: "no_candidate" },
      { memberId: "m4", outcome: "needs_identity", reason: "relocate.needs_identity" },
    ],
  });
  assert.deepEqual(model.matchedIds, ["m1"]);
  assert.equal(model.rows.length, 4);
  assert.equal(model.rows[1].reason, "source.mismatch");
  assert.equal(model.rows[3].outcome, "needs_identity");
  assert.equal(relocationOutcomeLabel("match"), "可重连");
  assert.equal(relocationOutcomeLabel("needs_identity"), "需建立身份");
  assert.equal(relocationOutcomeLabel("moved"), "已重连");
  assert.equal(relocationOutcomeLabel("mismatch"), "内容不符");
});

test("reconnect list and stale intent guard", () => {
  const rows = reconnectListModel({ sources: [{ sha256: "aa", fileName: "a.png", oldLocation: "/x" }] });
  assert.equal(rows[0].sha256, "aa");
  assert.equal(projectIntent(3, 2), 3);
  assert.equal(projectIntent(3, 5), 5);
});
