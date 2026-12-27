// SPDX-License-Identifier: MPL-2.0
import { DataTexture, LinearFilter, MeshBasicMaterial, type WebGLProgramParametersWithUniforms } from "three";

/** Shows a photo with its adjustments, given as `curves` from adjustments.ts. */
export class PhotoMaterial extends MeshBasicMaterial {
  readonly #curves = new DataTexture(new Uint8Array(256 * 4), 256, 1);

  constructor() {
    super();
    this.#curves.magFilter = LinearFilter;
    this.#curves.minFilter = LinearFilter;
  }

  setCurves(curves: Uint8Array) {
    this.#curves.image.data?.set(curves);
    this.#curves.needsUpdate = true;
  }

  // Exports change the levels stored in a JPEG, so do it after the conversion
  // from linear light.
  onBeforeCompile(shader: WebGLProgramParametersWithUniforms) {
    shader.uniforms.curves = { value: this.#curves };
    shader.fragmentShader = `uniform sampler2D curves;\n${shader.fragmentShader}`.replace("#include <colorspace_fragment>", `
      #include <colorspace_fragment>
      vec3 levels = (clamp(gl_FragColor.rgb, 0.0, 1.0) * 255.0 + 0.5) / 256.0;
      gl_FragColor.r = texture2D(curves, vec2(levels.r, 0.5)).r;
      gl_FragColor.g = texture2D(curves, vec2(levels.g, 0.5)).g;
      gl_FragColor.b = texture2D(curves, vec2(levels.b, 0.5)).b;
    `);
  }

  dispose() {
    this.#curves.dispose();
    super.dispose();
  }
}
