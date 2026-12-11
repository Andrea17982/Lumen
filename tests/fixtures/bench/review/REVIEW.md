# Asset service contract

- `resolveAsset(name)` resolves only inside `public/`. A path that escapes it throws.
- `page(items, pageSize, page)` is zero-based. `pageSize` must be a positive integer and
  `page` a non-negative integer; invalid values throw. A page past the end returns `[]`.
- `canEdit(user, ownerId)` is true only for an admin or the owner.
