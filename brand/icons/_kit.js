// Ícones de módulo do NEXORA — esculturas de voxel no mesmo material da marca
// (brand/nexora-mark.js). Cada arquivo desta pasta chama `icone(id, nome, desenhar)`.
// Gerar as tiras de 24 quadros (96×96, fundo transparente) com:
//   node brand/icons/render.js
const PALETA = [0x0b0e14, 0x1a2230, 0x2e3d52, 0x51687f, 0x7b5cff, 0xa48dff, 0xe6dfff];

// Materiais: rampas de 3 tons da paleta (sombra, meio, luz).
const M = {
  escuro: { r: [2, 3, 3] },   // ardósia (clara o bastante para ler sobre o poço)
  claro: { r: [3, 3, 6] },    // ardósia iluminada
  violeta: { r: [4, 5, 6] },
  violetaHi: { r: [5, 6, 6] },
  lavanda: { r: [5, 6, 6] },
  papel: { r: [6, 6, 6] },
};

function icone(id, nome, desenhar, cam) {
  return ({ makeBuilder, makeSculpt, KIT: K }) => ({
    id: 'nexora-icone-' + id,
    name: 'NEXORA ícone — ' + nome,
    seed: 11,
    build(seed) {
      const B = makeBuilder(seed, PALETA);
      const S = K.sculpt(makeSculpt(B));
      // caixa com aresta arredondada, no padrão da marca
      const cx = (c, h, m, o) => S.box(c, h, m, Object.assign({ res: 0.07, rd: 0.03 }, o || {}));
      const bola = (c, h, m, o) => S.ball(c, h, m, Object.assign({ res: 0.07 }, o || {}));
      desenhar({ S, cx, bola, M });
      S.bake();
      return B.finish(Object.assign({
        cam: { target: [0, 0.95, 0], dist: 4.9, pitch: 0.42, yaw: 0.6 },
        detail: 15, dither: 0.18, radius: 6,
      }, cam || {}));
    },
  });
}

module.exports = { icone, M, PALETA };
