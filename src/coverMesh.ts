// SPDX-License-Identifier: MPL-2.0
import {
  BackSide, DataTexture, LinearFilter, MathUtils, Mesh, ShaderMaterial, SphereGeometry, Texture, Vector3, type Quaternion,
} from "three";
import { maxCoverSize } from "./cover";

// Keep these and the maths below in step with `src-tauri/src/stitching/cover.rs`,
// which explains them and draws the same cover in exports.
const solid = 0.75;
const cells = 24;
const sigma = cells / 4;
const reach = 3 * cells / 4;
const samples = 4;
const outputSize = 2 * cells;
const inputSize = outputSize + 2 * reach;

/** The preview, reduced to keep changes of the size and horizon smooth. */
export function readPanorama(image: CanvasImageSource): ImageData | null {
  const canvas = document.createElement("canvas");
  canvas.width = 1024;
  canvas.height = 512;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  context.imageSmoothingQuality = "high";
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  return context.getImageData(0, 0, canvas.width, canvas.height);
}

/**
 * Blurred colours of the adjusted bottom. `rotation` leads to the panorama's
 * axes, and `curves` come from adjustments.ts.
 */
function blur({ data, width, height }: ImageData, radius: number, rotation: Quaternion, curves: Uint8Array) {
  const input = new Float32Array(inputSize * inputSize * 3);
  const direction = new Vector3();
  const position = (sample: number) => ((sample + 0.5) / samples - cells - reach) / cells * radius;
  for (let row = 0; row < inputSize * samples; row++) {
    for (let col = 0; col < inputSize * samples; col++) {
      const { x, y, z } = direction.set(position(col), -1, -position(row)).applyQuaternion(rotation);
      const across = Math.floor((Math.atan2(x, -z) / (2 * Math.PI) + 0.5) * width);
      const down = Math.floor((0.5 - Math.atan2(y, Math.hypot(x, z)) / Math.PI) * height);
      const source = (Math.min(down, height - 1) * width + Math.min(across, width - 1)) * 4;
      const cell = (Math.floor(row / samples) * inputSize + Math.floor(col / samples)) * 3;
      for (let channel = 0; channel < 3; channel++) input[cell + channel] += curves[data[source + channel] * 4 + channel] / samples ** 2;
    }
  }

  const kernel = Array.from({ length: 2 * reach + 1 }, (_, cell) => Math.exp(-0.5 * ((cell - reach) / sigma) ** 2));
  const total = kernel.reduce((sum, weight) => sum + weight, 0);
  const weighted = (values: Float32Array, first: number, step: number) =>
    kernel.reduce((sum, weight, index) => sum + values[first + index * step] * weight, 0) / total;
  const rows = new Float32Array(inputSize * outputSize * 3);
  for (let row = 0; row < inputSize; row++) {
    for (let col = 0; col < outputSize; col++) {
      for (let channel = 0; channel < 3; channel++) {
        rows[(row * outputSize + col) * 3 + channel] = weighted(input, (row * inputSize + col) * 3 + channel, 3);
      }
    }
  }
  const output = new Uint8ClampedArray(outputSize * outputSize * 4).fill(255);
  for (let index = 0; index < outputSize * outputSize; index++) {
    for (let channel = 0; channel < 3; channel++) {
      output[index * 4 + channel] = weighted(rows, index * 3 + channel, outputSize * 3);
    }
  }
  return output;
}

/**
 * Covers the bottom of the scene, inside the sphere with the panorama. It
 * stays at the bottom when a correction turns the sphere.
 */
export class CoverMesh extends Mesh<SphereGeometry, ShaderMaterial> {
  readonly #blur = new DataTexture(new Uint8ClampedArray(outputSize * outputSize * 4), outputSize, outputSize);
  readonly #logo = new Texture<HTMLImageElement>();

  constructor() {
    const widest = MathUtils.degToRad(maxCoverSize / 2);
    super(new SphereGeometry(0.9, 64, 16, 0, 2 * Math.PI, Math.PI - widest, widest), new ShaderMaterial({
      side: BackSide,
      transparent: true,
      depthTest: false,
      uniforms: { radius: { value: 1 }, blurred: { value: null }, logo: { value: null }, hasLogo: { value: false } },
      vertexShader: `
        varying vec3 ray;
        void main() {
          ray = position;
          gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
        }
      `,
      // Colours stay in sRGB, so that they mix like they do in an export.
      fragmentShader: `
        uniform float radius;
        uniform sampler2D blurred, logo;
        uniform bool hasLogo;
        varying vec3 ray;
        const float SOLID = ${solid};
        void main() {
          vec2 point = vec2(ray.x, -ray.z) / (-ray.y * radius);
          float distance = length(point);
          // Read the textures first, as their detail depends on nearby pixels.
          vec3 color = texture2D(blurred, point * 0.5 + 0.5).rgb;
          vec4 mark = texture2D(logo, point / SOLID * 0.5 + 0.5);
          if (distance >= 1.0) discard;
          // The logo is multiplied by its opacity.
          if (hasLogo && distance < SOLID) color = color * (1.0 - mark.a) + mark.rgb;
          gl_FragColor = vec4(color, 1.0 - smoothstep(SOLID, 1.0, distance));
        }
      `,
    }));
    this.#blur.magFilter = LinearFilter;
    this.#blur.minFilter = LinearFilter;
    this.material.uniforms.blurred.value = this.#blur;
    this.material.uniforms.logo.value = this.#logo;
    this.visible = false;
  }

  update(panorama: ImageData, size: number, rotation: Quaternion, curves: Uint8Array) {
    const radius = Math.tan(MathUtils.degToRad(size / 2));
    this.material.uniforms.radius.value = radius;
    this.#blur.image.data?.set(blur(panorama, radius, rotation, curves));
    this.#blur.needsUpdate = true;
  }

  setLogo(image: HTMLImageElement | null) {
    this.material.uniforms.hasLogo.value = !!image;
    if (!image) return;
    this.#logo.image = image;
    this.#logo.needsUpdate = true;
  }

  setAnisotropy(anisotropy: number) {
    this.#logo.anisotropy = anisotropy;
  }

  dispose() {
    this.#blur.dispose();
    this.#logo.dispose();
    this.geometry.dispose();
    this.material.dispose();
  }
}
