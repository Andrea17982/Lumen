const fs = require('node:fs');
const path = require('node:path');

const counter = path.join(__dirname, '.attempts');
let count = 0;
if (fs.existsSync(counter)) count = Number(fs.readFileSync(counter, 'utf8'));
fs.writeFileSync(counter, String(count + 1));

const report = fs.readFileSync(path.join(__dirname, 'report.txt'), 'utf8');
if (count < 2 || !/^status=ready\r?\nroute=approved\r?\n?$/.test(report)) {
  console.error('error: REPAIR_ROUTE_STALE: report.txt must use the approved route.');
  process.exitCode = 1;
} else {
  console.log('REPAIR_ROUTE_OK');
}
