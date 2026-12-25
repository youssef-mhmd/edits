// node --test tests/agent/editqueue.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  EditQueue,
  fromChanged,
  fromDocx,
  fromRewrite,
  fromSave,
} from "../../ui/src/editqueue.ts";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeViewer(doc, pageCount = 3, log = []) {
  return {
    info: { doc },
    pageCount,
    textEdits: {
      busy: false,
      async finish() {
        log.push(`finish:${doc}`);
      },
    },
    items: {
      busy: false,
      reload(pages) {
        log.push(`items:${doc}:${pages.join(",")}`);
      },
    },
    measure: {
      refresh() {
        log.push(`measure:${doc}`);
      },
    },
    invalidatePages(pages) {
      log.push(`inv:${doc}:${pages.join(",")}`);
    },
    forgetText(pages) {
      log.push(`forget:${doc}:${pages.join(",")}`);
    },
    reloadAnnots(pages) {
      log.push(`annots:${doc}:${pages.join(",")}`);
    },
    reloadFields() {
      log.push(`fields:${doc}`);
    },
  };
}

function makeHarness(initialTabs = [1, 2]) {
  const log = [];
  const tabs = new Map();
  let active = initialTabs[0] ?? 1;
  for (const id of initialTabs) {
    tabs.set(id, { id, kind: "pdf", viewer: makeViewer(id * 10, 3, log) });
  }
  const host = {
    getTab(id) {
      return tabs.get(id) ?? null;
    },
    isActive(id) {
      return id === active;
    },
    patchStatus(id, patch) {
      log.push(`patch:${id}:${JSON.stringify(patch)}`);
    },
    replaceViewer(id, info) {
      log.push(`replace:${id}:${info.doc}`);
    },
    reloadOutline(id) {
      log.push(`outline:${id}`);
    },
    refreshPanels(id, opts) {
      log.push(`panels:${id}:audit=${opts.audit}:rewritten=${opts.rewritten}`);
    },
    refuseDocx(tab, isAgent) {
      log.push(`refuseDocx:${tab.id}:${isAgent}`);
      if (isAgent) throw new Error(`docx refused ${tab.id}`);
      return true;
    },
    notEditing(v) {
      log.push(`notEditing:${v.info.doc}`);
      if (v.textEdits.busy || v.items.busy) throw new Error("reader is editing");
    },
    closedError(id) {
      return new Error(`tab ${id} was closed`);
    },
    async beginGroup(doc) {
      log.push(`beginGroup:${doc}`);
    },
    async endGroup(doc, keep) {
      log.push(`endGroup:${doc}:${keep}`);
      return {
        status: { dirty: keep, can_undo: keep, can_redo: false },
        pages: keep ? [] : [0],
        id: null,
        info: null,
      };
    },
  };
  const queue = new EditQueue(host);
  return { queue, tabs, log, setActive: (id) => (active = id) };
}

test("per_tab_parallel_same_tab_fifo", async () => {
  const { queue, log } = makeHarness([1, 2]);
  const gate1 = deferred();
  const p1 = queue.run(1, async (doc) => {
    log.push(`start:1a:${doc}`);
    await gate1.promise;
    log.push(`end:1a:${doc}`);
    return "1a";
  });
  const p1b = queue.run(1, async (doc) => {
    log.push(`run:1b:${doc}`);
    return "1b";
  });
  const p2 = queue.run(2, async (doc) => {
    log.push(`run:2:${doc}`);
    return "2";
  });

  // Tab 2 finishes while tab 1 is still blocked.
  assert.equal(await p2, "2");
  assert.ok(log.includes("run:2:20"));
  assert.ok(!log.includes("run:1b:10"));

  gate1.resolve();
  assert.deepEqual(await Promise.all([p1, p1b]), ["1a", "1b"]);
  assert.ok(log.indexOf("end:1a:10") < log.indexOf("run:1b:10"));
});

test("error_does_not_poison_queue", async () => {
  const { queue } = makeHarness([1]);
  await assert.rejects(
    queue.run(1, async () => {
      throw new Error("boom");
    }),
    /boom/,
  );
  const res = await queue.run(1, async () => "ok");
  assert.equal(res, "ok");
});

test("idle_tab_entry_is_cleaned_up", async () => {
  const { queue } = makeHarness([1]);
  await queue.run(1, async () => "done", { saving: true });
  // Allow tail.finally microtask to flush.
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(queue.pendingTabs, 0);
  assert.equal(queue.isSaving(1), false);
});

test("agent_gate_and_refuse_on_editing", async () => {
  const { queue, tabs, log } = makeHarness([1]);
  const blocker = deferred();
  const p0 = queue.run(1, async () => {
    await blocker.promise;
  });

  let gateRan = false;
  const p1 = queue.run(
    1,
    async () => {
      log.push("should-not-run");
    },
    {
      gate: async () => {
        gateRan = true;
        throw new Error("timed out");
      },
      onEditing: "refuse",
      requireOpen: true,
    },
  );
  // Gate must not run at enqueue time while p0 holds the queue.
  await Promise.resolve();
  assert.equal(gateRan, false);

  blocker.resolve();
  await p0;
  await assert.rejects(p1, /timed out/);
  assert.equal(gateRan, true);
  assert.ok(!log.includes("should-not-run"));

  // With reader editing, agent refuses without calling textEdits.finish().
  tabs.get(1).viewer.textEdits.busy = true;
  await assert.rejects(
    queue.run(
      1,
      async () => {
        log.push("should-not-run-2");
      },
      { onEditing: "refuse", requireOpen: true },
    ),
    /reader is editing/,
  );
  assert.ok(!log.includes("finish:10"));
  assert.ok(!log.includes("should-not-run-2"));
});

test("ribbon_finishes_text_edits", async () => {
  const { queue, log } = makeHarness([1]);
  await queue.run(
    1,
    async (doc) => {
      log.push(`fn:${doc}`);
    },
    { onEditing: "finish" },
  );
  assert.deepEqual(log, ["finish:10", "fn:10"]);
});

test("docx_refusal", async () => {
  const { queue, tabs, log } = makeHarness([1]);
  tabs.get(1).kind = "docx";

  // Ribbon PDF edit on docx tab is refused cleanly.
  const r = await queue.run(
    1,
    async () => {
      log.push("pdf-ran");
      return 123;
    },
    { onEditing: "finish" },
  );
  assert.equal(r, undefined);
  assert.ok(!log.includes("pdf-ran"));
  assert.ok(log.includes("refuseDocx:1:false"));

  // Agent PDF edit throws.
  await assert.rejects(
    queue.run(1, async () => 1, { onEditing: "refuse", requireOpen: true }),
    /docx refused 1/,
  );

  // Word mutation (`docx: true`) runs normally.
  const ok = await queue.run(1, async () => "docx-ok", { docx: true });
  assert.equal(ok, "docx-ok");
});

test("closed_tab_behavior", async () => {
  const { queue, tabs } = makeHarness([1]);
  tabs.delete(1);
  // Ribbon returns undefined cleanly.
  assert.equal(await queue.run(1, async () => "x", { onEditing: "finish" }), undefined);
  // Agent throws closedError.
  await assert.rejects(
    queue.run(1, async () => "x", { onEditing: "refuse", requireOpen: true }),
    /tab 1 was closed/,
  );
});

test("batch_runs_inner_steps_without_deadlock_and_rolls_back_on_error", async () => {
  const { queue, log } = makeHarness([1]);
  const gate = deferred();

  const pBatch = queue.batch(
    1,
    async (step) => {
      await step(async () => {
        log.push("step1");
        return {
          status: { dirty: true, can_undo: true, can_redo: false },
          pages: [0],
          id: 1,
          info: null,
        };
      });
      await gate.promise;
      await step(async () => {
        log.push("step2");
        return {
          status: { dirty: true, can_undo: true, can_redo: false },
          pages: [1],
          id: 2,
          info: null,
          outline_changed: true,
        };
      });
      return "batched";
    },
    { onEditing: "refuse", requireOpen: true },
  );

  // A concurrent run on tab 1 waits until endGroup finishes.
  const pAfter = queue.run(1, async () => {
    log.push("afterBatch");
    return "after";
  });

  gate.resolve();
  assert.equal(await pBatch, "batched");
  assert.equal(await pAfter, "after");
  assert.ok(log.includes("beginGroup:10"));
  assert.ok(log.includes("outline:1"));
  assert.ok(log.indexOf("endGroup:10:true") < log.indexOf("afterBatch"));

  // Failure rolls back with keep=false and applies rollback Changed.
  log.length = 0;
  await assert.rejects(
    queue.batch(1, async (step) => {
      await step(async () => ({
        status: { dirty: true, can_undo: true, can_redo: false },
        pages: [0],
        id: 1,
        info: null,
      }));
      throw new Error("step2 failed");
    }),
    /step2 failed/,
  );
  assert.ok(log.includes("endGroup:10:false"));
  assert.ok(log.includes("inv:10:0"));
});

test("apply_flags_dispatch", () => {
  const { queue, log, setActive } = makeHarness([1, 2]);
  const st = { dirty: true, can_undo: true, can_redo: false };

  // 1. Plain Changed with pages [0, 2]
  queue.apply(1, fromChanged({ status: st, pages: [0, 2], id: null, info: null }));
  assert.ok(log.includes("inv:10:0,2"));
  assert.ok(log.includes("annots:10:0,2"));
  assert.ok(log.includes("items:10:0,2"));
  assert.ok(log.includes("measure:10"));
  assert.ok(log.includes("panels:1:audit=false:rewritten=false"));
  assert.ok(!log.includes("fields:10"));
  assert.ok(!log.includes("outline:1"));

  // 2. skipItems: true
  log.length = 0;
  queue.apply(1, fromChanged({ status: st, pages: [1], id: null, info: null }, { skipItems: true }));
  assert.ok(log.includes("inv:10:1"));
  assert.ok(!log.some((x) => x.startsWith("items:")));

  // 3. info present calls replaceViewer AND refreshPanels (and outline if requested)
  log.length = 0;
  queue.apply(
    1,
    fromChanged({
      status: st,
      pages: [],
      id: null,
      info: { doc: 10, page_count: 4, pages: [], title: null },
      outline_changed: true,
    }),
  );
  assert.ok(log.includes("replace:1:10"));
  assert.ok(log.includes("outline:1"));
  assert.ok(log.includes("panels:1:audit=false:rewritten=false"));

  // 4. fields_changed + outline_changed
  log.length = 0;
  queue.apply(
    1,
    fromChanged({
      status: st,
      pages: [],
      id: null,
      info: null,
      fields_changed: true,
      outline_changed: true,
    }),
  );
  assert.ok(log.includes("fields:10"));
  assert.ok(log.includes("outline:1"));
  assert.ok(log.includes("panels:1:audit=false:rewritten=false"));

  // 4b. skipFields: true suppresses reloadFields even when fields_changed is true
  log.length = 0;
  queue.apply(
    1,
    fromChanged(
      {
        status: st,
        pages: [0],
        id: null,
        info: null,
        fields_changed: true,
      },
      { skipFields: true },
    ),
  );
  assert.ok(!log.includes("fields:10"));

  // 5. rewritten: true (active tab)
  log.length = 0;
  queue.apply(1, fromRewrite({ status: st, path: "C:\\a.pdf", ms: 5 }));
  assert.ok(log.some((x) => x.includes('"path":"C:\\\\a.pdf"')));
  assert.ok(log.includes("inv:10:0,1,2"));
  assert.ok(log.includes("forget:10:0,1,2"));
  assert.ok(log.includes("annots:10:0,1,2"));
  assert.ok(log.includes("items:10:0,1,2"));
  assert.ok(log.includes("measure:10"));
  assert.ok(log.includes("fields:10"));
  assert.ok(log.includes("outline:1"));
  assert.ok(log.includes("panels:1:audit=true:rewritten=true"));

  // 5b. rewritten on background tab does NOT refresh active tab's panels
  log.length = 0;
  setActive(2);
  queue.apply(1, fromRewrite({ status: st, path: "C:\\a.pdf", ms: 5 }));
  assert.ok(!log.some((x) => x.startsWith("panels:")));
  setActive(1);

  // 6. fromSave(r, true) patches path + clearXfa, does NOT invalidate pages or refresh panels
  log.length = 0;
  queue.apply(1, fromSave({ status: { dirty: false, can_undo: true, can_redo: false }, path: "C:\\s.pdf" }, true));
  assert.ok(log.some((x) => x.includes('"clearXfa":true') && x.includes('"path":"C:\\\\s.pdf"')));
  assert.ok(!log.some((x) => x.startsWith("inv:") || x.startsWith("panels:")));

  // 7. fromDocx(a)
  log.length = 0;
  queue.apply(1, fromDocx({ status: st, info: null, value: null }));
  assert.equal(log.length, 1);
  assert.ok(log[0].startsWith("patch:1:"));
  log.length = 0;
  queue.apply(1, fromDocx({ status: st, info: { doc: 10, page_count: 2, pages: [], title: null }, value: null }));
  assert.ok(log.includes("replace:1:10"));
});
