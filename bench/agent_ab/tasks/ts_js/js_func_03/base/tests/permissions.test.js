import test from "node:test";
import assert from "node:assert/strict";
import { resolvePermissions } from "../src/permissions.js";

const ROLES = [
  { name: "viewer", permissions: ["read"] },
  { name: "editor", permissions: ["write"], inherits: ["viewer"] },
  { name: "admin", permissions: ["manage"], inherits: ["editor"] },
];

test("existing direct resolution", () => {
  assert.deepEqual(resolvePermissions(ROLES, ["editor", "viewer"]), ["read", "write"]);
});

test("inherit option resolves parents", () => {
  assert.deepEqual(resolvePermissions(ROLES, ["admin"], { inherit: true }), ["manage", "read", "write"]);
  assert.deepEqual(resolvePermissions(ROLES, ["admin"]), ["manage"]);
});

test("inherit option detects cycles", () => {
  const cyclic = [
    { name: "a", permissions: ["x"], inherits: ["b"] },
    { name: "b", permissions: ["y"], inherits: ["a"] },
  ];
  assert.throws(() => resolvePermissions(cyclic, ["a"], { inherit: true }), /cycle/);
});
