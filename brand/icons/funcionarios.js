// Funcionários — uma pessoa de terno com gravata e crachá.
module.exports = require('./_kit').icone('funcionarios', 'Funcionários', ({ cx, bola, M }) => {
  cx([0, 0.6, 0], [0.62, 0.6, 0.34], M.escuro, { rd: 0.12 });          // terno
  cx([0, 0.78, 0.35], [0.16, 0.42, 0.02], M.papel);                    // camisa
  cx([0, 0.74, 0.38], [0.07, 0.34, 0.02], M.violeta);                  // gravata
  cx([0.36, 0.72, 0.36], [0.12, 0.09, 0.02], M.violetaHi);             // crachá
  bola([0, 1.62, 0], [0.38, 0.38, 0.38], M.claro);                     // cabeça
});
