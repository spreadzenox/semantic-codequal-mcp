Extend `resolvePermissions(roleDefinitions, roleNames, options)` in `src/permissions.js` with an `inherit` option.

When `options.inherit` is `false` or omitted, behavior stays as today. When `true`, recursively include permissions of roles listed in each role's `inherits` array and throw an `Error` if a cycle is encountered. Results remain sorted unique permission names.
