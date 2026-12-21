// Vender — caixa registradora: corpo, gaveta, teclas, visor e cupom.
module.exports = require('./_kit').icone('vender', 'Vender', ({ cx, M }) => {
  cx([0, 0.42, 0], [1.05, 0.42, 0.8], M.escuro);                // corpo
  cx([0, 0.24, 0.82], [0.82, 0.13, 0.04], M.claro);             // frente da gaveta
  cx([0, 0.24, 0.88], [0.16, 0.05, 0.03], M.violeta);           // puxador
  for (let i = 0; i < 3; i++) for (let j = 0; j < 2; j++)        // teclas
    cx([-0.62 + i * 0.36, 0.9, 0.5 - j * 0.36], [0.13, 0.07, 0.13], M.violeta);
  cx([0.55, 1.2, -0.4], [0.09, 0.36, 0.09], M.claro);           // haste do visor
  cx([0.45, 1.75, -0.4], [0.52, 0.3, 0.09], M.violetaHi);       // visor
  cx([-0.55, 1.3, -0.45], [0.24, 0.46, 0.03], M.papel);         // cupom
});
