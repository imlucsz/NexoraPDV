// Gera ui/brand/icons/<id>.png (tira de 5 quadros de 96×96, descanso no índice 2) para cada ícone.
// Uso: node brand/icons/render.js [id ...]
const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');
const INK = process.env.INK_STUDIO || 'C:/Tools/ink-studio/cli/ink-studio.js';
const raiz = path.resolve(__dirname, '..', '..');
const saida = path.join(raiz, 'ui', 'brand', 'icons');
const tmp = path.join(require('os').tmpdir(), 'nexora-icones');
const ids = process.argv.slice(2).length ? process.argv.slice(2)
  : fs.readdirSync(__dirname).filter(f => f.endsWith('.js') && !f.startsWith('_') && f !== 'render.js').map(f => f.replace(/\.js$/, ''));
fs.mkdirSync(saida, { recursive: true });
for (const id of ids) {
  const dir = path.join(tmp, id);
  execFileSync('node', [INK, 'atlas', path.join(__dirname, id + '.js'), '--directions', '24', '--pitches', '0.42', '--w', '96', '--h', '96', '--out', dir], { stdio: 'inherit' });
  // 5 quadros [22,23,0,1,2]: balanço de ±30° em torno da pose de frente
  execFileSync('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', path.join(__dirname, 'tira.ps1'), '-Src', path.join(dir, 'color.png'), '-Dst', path.join(saida, id + '.png')], { stdio: 'inherit' });
  console.log('ok', id);
}
