// Clientes — duas pessoas, a da frente em destaque.
module.exports = require('./_kit').icone('clientes', 'Clientes', ({ cx, bola, M }) => {
  cx([0.48, 0.55, -0.3], [0.42, 0.55, 0.28], M.escuro, { rd: 0.12 });   // corpo de trás
  bola([0.48, 1.52, -0.3], [0.34, 0.34, 0.34], M.claro);                 // cabeça de trás
  cx([-0.42, 0.48, 0.3], [0.44, 0.48, 0.3], M.violeta, { rd: 0.12 });   // corpo da frente
  bola([-0.42, 1.36, 0.3], [0.34, 0.34, 0.34], M.violetaHi);             // cabeça da frente
});
