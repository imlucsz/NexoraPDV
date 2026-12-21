// Configurações — três controles deslizantes em alturas diferentes.
module.exports = require('./_kit').icone('configuracoes', 'Configurações', ({ cx, M }) => {
  cx([0, 0.1, 0], [1.15, 0.1, 0.5], M.escuro);                  // base
  const k = [1.35, 0.7, 1.05];
  for (let i = 0; i < 3; i++) {
    const x = -0.7 + i * 0.7;
    cx([x, 1.05, 0], [0.07, 0.9, 0.07], M.claro);               // trilho
    cx([x, k[i], 0.02], [0.24, 0.17, 0.2], i === 1 ? M.violetaHi : M.violeta); // botão
  }
});
