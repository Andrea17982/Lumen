'use strict';

const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, 'public');

function resolveAsset(name) {
  const file = path.resolve(ROOT, name);
  if (file !== ROOT && !file.startsWith(`${ROOT}${path.sep}`)) {
    throw new Error('asset outside public');
  }
  return file;
}

function readAsset(name) {
  return fs.readFileSync(resolveAsset(name), 'utf8');
}

function page(items, pageSize, pageNumber) {
  if (!Number.isInteger(pageSize) || pageSize <= 0) throw new Error('invalid page size');
  if (!Number.isInteger(pageNumber) || pageNumber < 0) throw new Error('invalid page');
  const start = pageNumber * pageSize;
  return items.slice(start, start + pageSize);
}

function canEdit(user, ownerId) {
  return user.role === 'admin' || user.id === ownerId;
}

module.exports = { resolveAsset, readAsset, page, canEdit };
