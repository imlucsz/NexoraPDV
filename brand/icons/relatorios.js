// Relatórios — prancheta com folha, linhas e um pequeno gráfico.
module.exports = require('./_kit').icone('relatorios', 'Relatórios', ({ cx, M }) => {
  cx([0, 1.05, -0.08], [0.82, 1.05, 0.07], M.escuro);           // prancheta
  cx([0, 0.98, 0.02], [0.66, 0.88, 0.03], M.papel);             // folha
  cx([0, 2.02, 0.06], [0.3, 0.13, 0.09], M.violeta);            // presilha
  for (let i = 0; i < 3; i++)                                    // linhas
    cx([-0.1, 1.55 - i * 0.26, 0.07], [0.42, 0.045, 0.02], M.escuro);
  const h = [0.18, 0.3, 0.44];                                   // gráfico
  for (let i = 0; i < 3; i++)
    cx([-0.34 + i * 0.3, 0.26 + h[i] / 2, 0.08], [0.1, h[i] / 2, 0.03], i === 2 ? M.violetaHi : M.violeta);
});
