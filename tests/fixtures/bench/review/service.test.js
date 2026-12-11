'use strict';

const assert = require('node:assert/strict');
const { resolveAsset, page, canEdit } = require('./service');

assert.match(resolveAsset('css/site.css'), /public[\\/]css[\\/]site\.css$/);
assert.deepEqual(page([1, 2, 3, 4], 2, 0), [1, 2]);
assert.deepEqual(page([1, 2, 3, 4], 2, 1), [3, 4]);
assert.equal(canEdit({ id: 'u1', role: 'admin' }, 'u2'), true);
assert.equal(canEdit({ id: 'u1', role: 'member' }, 'u1'), true);

console.log('service tests passed');
