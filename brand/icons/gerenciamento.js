// Gerenciamento — gráfico de barras crescente sobre uma base.
module.exports = require('./_kit').icone('gerenciamento', 'Gerenciamento', ({ cx, M }) => {
  cx([0, 0.09, 0], [1.2, 0.09, 0.6], M.escuro);                 // base
  const h = [0.45, 0.8, 1.2, 1.7];
  const m = [M.escuro, M.claro, M.violeta, M.violetaHi];
  for (let i = 0; i < 4; i++)
    cx([-0.84 + i * 0.56, 0.18 + h[i] / 2, 0], [0.2, h[i] / 2, 0.24], m[i]);
});
