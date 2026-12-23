export function resolvePermissions(roleDefinitions, roleNames, options = {}) {
  const byName = new Map();
  for (const role of roleDefinitions) {
    byName.set(role.name, role);
  }
  const granted = new Set();
  for (const name of roleNames) {
    const role = byName.get(name);
    if (!role) continue;
    for (const permission of role.permissions) {
      granted.add(permission);
    }
  }
  return [...granted].sort();
}
