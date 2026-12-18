import sharp from "sharp";

export function screen(text) {
  return sharp(
    Buffer.from(
      `<svg xmlns="http://www.w3.org/2000/svg" width="360" height="100">
      <rect width="100%" height="100%" fill="white"/>
      <text x="20" y="58" font-size="24">${text}</text>
    </svg>`,
    ),
  );
}
