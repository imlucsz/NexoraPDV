// Contas a receber — documento com linhas e um selo de entrada (sinal de mais).
module.exports = require('./_kit').icone('contas-receber', 'Contas a receber', ({ cx, M }) => {
  cx([-0.2, 1.05, -0.1], [0.72, 1.0, 0.06], M.papel);           // folha
  for (let i = 0; i < 4; i++)                                    // linhas de texto
    cx([-0.3 + (i === 3 ? -0.18 : 0), 1.7 - i * 0.34, -0.02], [i === 3 ? 0.3 : 0.48, 0.05, 0.02], M.escuro);
  cx([0.62, 0.5, 0.25], [0.5, 0.5, 0.12], M.violeta);           // selo
  cx([0.62, 0.5, 0.39], [0.3, 0.09, 0.03], M.papel);            // sinal de mais (horizontal)
  cx([0.62, 0.5, 0.39], [0.09, 0.3, 0.03], M.papel);            // sinal de mais (vertical)
});
