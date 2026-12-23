Implement `TagSlug(label string) (string, error)` in `tags.go`.

Use the package's existing text slug rules to normalize the label and return `tag-` followed by the slug. Invalid input must return an error. Keep existing slug behavior intact.
