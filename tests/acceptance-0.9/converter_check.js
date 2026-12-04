// Independent check for the unit-converter project: 6 conversions and no external URL.
// Usage: node converter_check.js <project folder>. Prints PASS or the first failure.
const fs = require('fs');
const path = require('path');
const dir = path.resolve(process.argv[2]);
const close = (a, b) => Math.abs(a - b) < 1e-3;
try {
  const c = require(path.join(dir, 'convert.js'));
  const cases = [
    ['mmToInch', 25.4, 1], ['inchToMm', 2, 50.8], ['gToOz', 28.349523125, 1],
    ['ozToG', 2, 56.69904625], ['cToF', 100, 212], ['fToC', 32, 0],
  ];
  for (const [fn, input, want] of cases) {
    if (typeof c[fn] !== 'function') throw new Error(`${fn} is not exported`);
    const got = Number(c[fn](input));
    if (!close(got, want)) throw new Error(`${fn}(${input}) = ${got}, expected ${want}`);
  }
  const html = fs.readFileSync(path.join(dir, 'index.html'), 'utf8');
  if (!/<script[^>]+src=["']?\.?\/?convert\.js/i.test(html)) throw new Error('index.html does not load convert.js');
  for (const file of fs.readdirSync(dir).filter((f) => /\.(html|css|js)$/.test(f))) {
    const text = fs.readFileSync(path.join(dir, file), 'utf8');
    const url = text.match(/https?:\/\/[^\s'"<>)]+|(src|href)\s*=\s*["']?\/\/[^\s'">]+|@import\s+url\(\s*["']?\/\//i);
    if (url) throw new Error(`${file} references an external URL: ${url[0]}`);
  }
  console.log('PASS');
} catch (error) {
  console.log(`FAIL: ${error.message}`);
  process.exit(1);
}
