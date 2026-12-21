// Estoque — três caixas empilhadas, a de cima em destaque.
module.exports = require('./_kit').icone('estoque', 'Estoque', ({ cx, M }) => {
  cx([-0.52, 0.5, 0.15], [0.52, 0.5, 0.52], M.escuro);          // caixa grande
  cx([-0.52, 0.5, 0.69], [0.12, 0.5, 0.02], M.claro);           // fita
  cx([0.62, 0.4, -0.2], [0.42, 0.4, 0.42], M.escuro);           // caixa média
  cx([0.62, 0.82, -0.2], [0.44, 0.04, 0.1], M.claro);           // fita da tampa
  cx([-0.1, 1.42, 0.0], [0.42, 0.4, 0.42], M.violeta);          // caixa de cima
  cx([-0.1, 1.84, 0.0], [0.44, 0.04, 0.1], M.violetaHi);        // fita da tampa
});
