<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import {
    Mesh, PerspectiveCamera, Scene, SphereGeometry,
    CanvasTexture, Matrix3, Quaternion, RepeatWrapping, SRGBColorSpace, ShaderMaterial, TextureLoader, Vector2, Vector3, Vector4, WebGLRenderer,
  } from "three";

  import { adjustmentLimits, curves, unadjusted, type Adjustments } from "./adjustments";
  import type { Correction } from "./correction";
  import { defaultCover, maxCoverSize, minCoverSize, type Cover } from "./cover";
  import { CoverMesh, readPanorama } from "./coverMesh";
  import { PhotoMaterial } from "./photoMaterial";
  import { rotation, turnFront } from "./rotation";
  import type { VideoGeometry } from "./video";
  import { aspects, outputSize, type Aspect, type FlatView } from "./view";

  let { url = "", name, video, geometry: videoGeometry, sourceWidth, destination = "", saving = false, correction = null, cover = null, latestCover = defaultCover, latestLogo = null, adjustments = null, otherSelected = 0, copied = false, onSave, onChooseDestination, onCorrect, onCover, onChooseLogo, onAdjust, onCopyAdjustments }: {
    url?: string;
    name: string;
    video?: HTMLVideoElement;
    geometry?: VideoGeometry;
    /** Width of the full-resolution panorama that views are saved from. */
    sourceWidth?: number;
    destination?: string;
    saving?: boolean;
    /** Offers to frame a view and save it as a flat photo. */
    onSave?: (view: FlatView) => void;
    onChooseDestination?: () => void;
    /** Applied to the levelled panorama at `url`. */
    correction?: Correction | null;
    /** Offers to change the front and horizon. */
    onCorrect?: (correction: Correction | null) => void;
    /** Hides the bottom of the corrected panorama. */
    cover?: Cover | null;
    /** The cover and logo used last, on any photo. */
    latestCover?: Cover;
    latestLogo?: string | null;
    /** Offers to hide the bottom. */
    onCover?: (cover: Cover | null) => void;
    /** Asks for an image and uses it as the logo of a cover with this size. */
    onChooseLogo?: (size: number) => void;
    /** Applied to the panorama, but not to the logo on a cover. */
    adjustments?: Adjustments | null;
    /** Offers to change the exposure, contrast and white balance. */
    onAdjust?: (adjustments: Adjustments | null) => void;
    /** Other photos selected in the library, and whether all have these adjustments. */
    otherSelected?: number;
    copied?: boolean;
    onCopyAdjustments?: () => void;
  } = $props();

  const defaultFov = 70;
  const minFov = 25;
  const maxFov = 100;
  const frameMargin = 16;
  const radians = Math.PI / 180;
  let canvas: HTMLCanvasElement;
  let yaw = $state(0);
  let pitch = $state(0);
  // Vertical field of view of the frame while framing a photo, or else of the
  // whole canvas. Resizing the window therefore never changes a framed photo.
  let fov = $state(defaultFov);
  let aspect = $state<Aspect | null>(null);
  let size = $state({ width: 1, height: 1 });
  const frame = $derived.by(() => {
    if (!aspect) return null;
    const ratio = aspects[aspect];
    const width = Math.max(1, Math.min(size.width - 2 * frameMargin, (size.height - 2 * frameMargin) * ratio));
    return { width, height: width / ratio };
  });
  const viewHeight = $derived(frame?.height ?? size.height);
  const output = $derived(aspect && sourceWidth ? outputSize(sourceWidth, fov, aspect) : null);
  let correcting = $state(false);
  const uncorrected: Correction = { heading: 0, tilt: 0, roll: 0 };
  const current = $derived(correction ?? uncorrected);
  // Straight ahead at the level horizon, below the centre when looking up.
  const horizonTop = $derived(size.height / 2 * (1 + Math.tan(pitch * radians) / Math.tan(fov * radians / 2)));
  // The view to return to, as the bottom is shown while its cover is changed.
  let covering = $state<{ yaw: number; pitch: number } | null>(null);
  let coverError = $state("");
  let logoImage = $state.raw<HTMLImageElement | null>(null);
  let panorama = $state.raw<ImageData | null>(null);
  const coverSize = $derived(cover?.size ?? latestCover.size);
  const coverStyle = $derived(!cover ? "none" : cover.logo ? "logo" : "blur");
  let adjusting = $state(false);
  const levels = $derived(adjustments ?? unadjusted);
  const levelCurves = $derived(curves(levels));
  const pointers = new Map<number, { x: number; y: number }>();
  let dragging = $state(false);
  let loading = $state(true);
  let error = $state("");
  let redraw = () => {};
  let coverMesh = $state.raw<CoverMesh | null>(null);
  let photoMaterial = $state.raw<PhotoMaterial | null>(null);

  function look(dx: number, dy: number) {
    yaw = (yaw + dx) % 360;
    pitch = Math.max(-90, Math.min(90, pitch + dy));
    redraw();
  }

  function zoom(delta: number) {
    fov = Math.max(minFov, Math.min(maxFov, fov + delta));
    redraw();
  }

  // Keep the scene in place while the frame around it changes shape.
  function setAspect(next: Aspect | null) {
    const scale = Math.tan(fov * radians / 2) / viewHeight;
    aspect = next;
    fov = Math.max(minFov, Math.min(maxFov, 2 * Math.atan(scale * viewHeight) / radians));
    redraw();
  }

  function toggleFrame(next: Aspect | null) {
    setAspect(next);
    canvas.focus({ preventScroll: true });
  }

  function toggleCorrecting(next: boolean) {
    correcting = next;
    canvas.focus({ preventScroll: true });
  }

  function toggleAdjusting(next: boolean) {
    adjusting = next;
    canvas.focus({ preventScroll: true });
  }

  function toggleCovering(next: boolean) {
    if (next) {
      covering = { yaw, pitch };
      pitch = -90;
    } else if (covering) {
      ({ yaw, pitch } = covering);
      covering = null;
    }
    redraw();
    canvas.focus({ preventScroll: true });
  }

  function useLogo() {
    if (latestLogo) onCover?.({ size: coverSize, logo: latestLogo });
    else onChooseLogo?.(coverSize);
  }

  function adjust(name: keyof Adjustments, value: number) {
    const next = { ...levels, [name]: value };
    onAdjust?.(Object.values(next).some(Boolean) ? next : null);
  }

  function enterAdjustment(input: HTMLInputElement, name: keyof Adjustments) {
    const limit = adjustmentLimits[name];
    // Match the precision of the sliders. Adding zero avoids a negative zero.
    const precision = name === "exposure" ? 10 : 1;
    if (Number.isFinite(input.valueAsNumber)) {
      adjust(name, Math.round(Math.max(-limit, Math.min(limit, input.valueAsNumber)) * precision) / precision + 0);
    }
    input.value = String(levels[name]);
  }

  function correct(next: Correction) {
    onCorrect?.(next.heading || next.tilt || next.roll ? next : null);
  }

  // Changing the front leaves the scene in place on the screen.
  function useAsFront() {
    correct(turnFront(current, yaw));
    yaw = 0;
  }

  function resetCorrection() {
    yaw = (yaw + current.heading) % 360;
    onCorrect?.(null);
  }

  function enterAngle(input: HTMLInputElement, axis: "tilt" | "roll", limit: number) {
    if (Number.isFinite(input.valueAsNumber)) {
      const angle = Math.round(Math.max(-limit, Math.min(limit, input.valueAsNumber)) * 10) / 10;
      correct({ ...current, [axis]: angle });
    }
    input.value = String(current[axis]);
  }

  function closeOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.preventDefault();
    if (covering) toggleCovering(false);
    else if (adjusting) toggleAdjusting(false);
    else toggleCorrecting(false);
  }

  function save() {
    if (aspect) onSave?.({ yaw, pitch, fov, aspect });
  }

  function reset() {
    yaw = 0;
    pitch = covering ? -90 : 0;
    fov = defaultFov;
    redraw();
  }

  function startDrag(event: PointerEvent) {
    if (event.button !== 0 || pointers.size >= 2) return;
    canvas.focus({ preventScroll: true });
    canvas.setPointerCapture(event.pointerId);
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    dragging = true;
  }

  function moveDrag(event: PointerEvent) {
    const previous = pointers.get(event.pointerId);
    if (!previous) return;
    const other = [...pointers.entries()].find(([id]) => id !== event.pointerId)?.[1];
    if (other) {
      const before = Math.hypot(previous.x - other.x, previous.y - other.y);
      const after = Math.hypot(event.clientX - other.x, event.clientY - other.y);
      if (before > 0 && after > 0) zoom(fov * (before / after - 1));
    } else {
      const degreesPerPixel = fov / viewHeight;
      look((previous.x - event.clientX) * degreesPerPixel, (event.clientY - previous.y) * degreesPerPixel);
    }
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
  }

  function endDrag(event: PointerEvent) {
    pointers.delete(event.pointerId);
    dragging = pointers.size > 0;
  }

  function wheel(event: WheelEvent) {
    event.preventDefault();
    const delta = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaY * 16
      : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? event.deltaY * canvas.clientHeight
      : event.deltaY;
    zoom(delta * 0.06);
  }

  function keydown(event: KeyboardEvent) {
    const step = fov / 10;
    switch (event.key) {
      case "ArrowLeft": look(-step, 0); break;
      case "ArrowRight": look(step, 0); break;
      case "ArrowUp": look(0, step); break;
      case "ArrowDown": look(0, -step); break;
      case "+":
      case "=": zoom(-8); break;
      case "-": zoom(8); break;
      case "Home": reset(); break;
      case "Escape":
        if (aspect) toggleFrame(null);
        else if (correcting) toggleCorrecting(false);
        else if (covering) toggleCovering(false);
        else if (adjusting) toggleAdjusting(false);
        else return;
        break;
      default: return;
    }
    event.preventDefault();
  }

  // Match the Rust projector's lens rotations, measured lens curve,
  // gravity basis and smooth overlap blend. Sample the decoded video directly
  // on the GPU, so opening a multi-gigabyte INSV needs no intermediate render.
  function videoMaterial(texture: CanvasTexture, geometry: VideoGeometry) {
    const { calibration, horizon, lensCurve } = geometry;
    const lens = (value: typeof calibration.left) => new Vector3(value.x, value.y, value.radius);
    // The rows of each rotation, which `set` reads in order.
    const rotation = (value: typeof calibration.left) => new Matrix3().set(...value.rotation[0], ...value.rotation[1], ...value.rotation[2]);
    return new ShaderMaterial({
      uniforms: {
        sourceVideo: { value: texture },
        sourceSize: { value: new Vector2(calibration.width, calibration.height) },
        leftLens: { value: lens(calibration.left) },
        rightLens: { value: lens(calibration.right) },
        leftRotation: { value: rotation(calibration.left) },
        rightRotation: { value: rotation(calibration.right) },
        lensCurve: { value: new Vector4(...lensCurve) },
        horizonRight: { value: new Vector3(...horizon.right) },
        horizonUp: { value: new Vector3(...horizon.up) },
        horizonForward: { value: new Vector3(...horizon.forward) },
      },
      vertexShader: `
        varying vec2 sphereUv;
        void main() {
          sphereUv = uv;
          gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
        }
      `,
      fragmentShader: `
        uniform sampler2D sourceVideo;
        uniform vec2 sourceSize;
        uniform vec3 leftLens, rightLens;
        uniform mat3 leftRotation, rightRotation;
        uniform vec4 lensCurve;
        uniform vec3 horizonRight, horizonUp, horizonForward;
        varying vec2 sphereUv;
        const float PI = 3.141592653589793;
        vec4 sampleLens(vec3 cameraRay, vec3 lens, mat3 rotation, float direction) {
          vec3 ray = rotation * cameraRay;
          float angle = min(acos(clamp(ray.z * direction, -1.0, 1.0)), 1.8);
          float square = angle * angle;
          float radius = angle * dot(lensCurve, vec4(1.0, square, square * square, square * square * square));
          float scale = radius * lens.z / max(length(ray.xy), 1e-8);
          vec2 pixel = lens.xy + vec2(-direction * ray.y, -ray.x) * scale;
          vec2 coord = (pixel + 0.5) / sourceSize;
          if (coord.x < 0.0 || coord.x > 1.0 || coord.y < 0.0 || coord.y > 1.0) return vec4(0.0, 0.0, 0.0, 1.0);
          return texture2D(sourceVideo, vec2(coord.x, 1.0 - coord.y));
        }
        void main() {
          float lon = (sphereUv.x - 0.5) * 2.0 * PI;
          float lat = (sphereUv.y - 0.5) * PI;
          vec3 ray = horizonRight * (cos(lat) * sin(lon))
                   + horizonUp * sin(lat)
                   + horizonForward * (cos(lat) * cos(lon));
          float beta = asin(clamp(ray.z, -1.0, 1.0));
          float blendAngle = 1.8 * PI / 180.0;
          if (beta <= -blendAngle) gl_FragColor = sampleLens(ray, leftLens, leftRotation, -1.0);
          else if (beta >= blendAngle) gl_FragColor = sampleLens(ray, rightLens, rightRotation, 1.0);
          else gl_FragColor = mix(sampleLens(ray, leftLens, leftRotation, -1.0), sampleLens(ray, rightLens, rightRotation, 1.0), smoothstep(-blendAngle, blendAngle, beta));
        }
      `,
    });
  }

  $effect(() => {
    void current;
    redraw();
  });

  $effect(() => {
    photoMaterial?.setCurves(levelCurves);
    redraw();
  });

  // Decode and scale the logo natively, like for an export.
  const logo = $derived(cover?.logo ?? null);
  $effect(() => {
    const path = logo;
    let stale = false;
    logoImage = null;
    coverError = "";
    if (path) void (async () => {
      try {
        const image = new Image();
        image.src = await invoke<string>("cover_logo", { path });
        await image.decode();
        if (!stale) logoImage = image;
      } catch (reason) {
        if (!stale) coverError = String(reason);
      }
    })();
    return () => { stale = true; };
  });

  $effect(() => {
    coverMesh?.setLogo(logoImage);
    redraw();
  });

  $effect(() => {
    if (!coverMesh) return;
    coverMesh.visible = !!cover && !!panorama;
    if (cover && panorama) coverMesh.update(panorama, cover.size, rotation(current), levelCurves);
    redraw();
  });

  onMount(() => {
    let renderer: WebGLRenderer;
    try {
      renderer = new WebGLRenderer({ canvas, antialias: false });
    } catch {
      loading = false;
      error = `WebGL is unavailable. Switch to ${video ? "Original" : "Flat"} to view the media.`;
      return;
    }

    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    const scene = new Scene();
    const camera = new PerspectiveCamera(defaultFov, 1, 0.01, 10);
    // Turn the sphere inside out and put the middle of the JPEG straight ahead.
    const geometry = new SphereGeometry(1, 96, 64);
    geometry.scale(-1, 1, 1);
    // Upload a bounded preview frame through a canvas. Linux WebKit's native
    // media textures are not consistently available to WebGL on all drivers.
    const videoCanvas = video && videoGeometry ? document.createElement("canvas") : null;
    if (videoCanvas && videoGeometry) {
      videoCanvas.width = Math.min(1920, videoGeometry.calibration.width);
      videoCanvas.height = videoCanvas.width / 2;
    }
    const videoContext = videoCanvas?.getContext("2d");
    const videoTexture = videoCanvas ? new CanvasTexture(videoCanvas) : null;
    let lastVideoTime = -1;
    const material = videoTexture && videoGeometry
      ? videoMaterial(videoTexture, videoGeometry)
      : new PhotoMaterial();
    if (material instanceof PhotoMaterial) photoMaterial = material;
    const sphere = new Mesh(geometry, material);
    const panoramaCentre = new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), -Math.PI / 2);
    scene.add(sphere);
    const bottom = onCover ? new CoverMesh() : null;
    if (bottom) {
      bottom.setAnisotropy(renderer.capabilities.getMaxAnisotropy());
      scene.add(bottom);
      coverMesh = bottom;
    }
    const direction = new Vector3();
    let disposed = false;
    let frame = 0;
    let textureReady = false;

    function draw() {
      const azimuth = yaw * Math.PI / 180;
      // Avoid the singular up-vector when looking exactly at either pole.
      const elevation = Math.max(-89.99, Math.min(89.99, pitch)) * Math.PI / 180;
      direction.set(
        Math.cos(elevation) * Math.sin(azimuth),
        Math.sin(elevation),
        -Math.cos(elevation) * Math.cos(azimuth),
      );
      camera.lookAt(direction);
      sphere.quaternion.copy(rotation(current).invert().multiply(panoramaCentre));
      camera.fov = 2 * Math.atan(Math.tan(fov * radians / 2) * size.height / viewHeight) / radians;
      camera.updateProjectionMatrix();
      if (video && videoCanvas && videoContext && videoTexture &&
          video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA &&
          video.currentTime !== lastVideoTime) {
        videoContext.drawImage(video, 0, 0, videoCanvas.width, videoCanvas.height);
        videoTexture.needsUpdate = true;
        lastVideoTime = video.currentTime;
      }
      renderer.render(scene, camera);
      if (video && !video.paused && !video.ended) redraw();
    }

    redraw = () => {
      if (disposed || frame || !textureReady) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        draw();
      });
    };

    function videoFrame() {
      if (!video || video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) return;
      lastVideoTime = -1;
      textureReady = true;
      loading = false;
      redraw();
    }

    const texture = videoTexture ?? new TextureLoader().load(url, loaded => {
      if (disposed || !(material instanceof PhotoMaterial)) return;
      loaded.colorSpace = SRGBColorSpace;
      loaded.wrapS = RepeatWrapping;
      // The panorama is stretched sideways near the poles. Without this, they
      // look smeared compared with a saved photo.
      loaded.anisotropy = renderer.capabilities.getMaxAnisotropy();
      material.map = loaded;
      material.needsUpdate = true;
      if (bottom) panorama = readPanorama(loaded.image);
      textureReady = true;
      loading = false;
      redraw();
    }, undefined, () => {
      if (disposed) return;
      loading = false;
      error = "Could not load the panorama texture.";
    });

    const videoEvents = ["loadeddata", "play", "pause", "seeked", "timeupdate"];
    if (videoTexture && video) {
      for (const event of videoEvents) video.addEventListener(event, videoFrame);
      videoFrame();
    }

    function resize() {
      const width = Math.max(1, canvas.clientWidth);
      const height = Math.max(1, canvas.clientHeight);
      size = { width, height };
      renderer.setSize(width, height, false);
      camera.aspect = width / height;
      // Resizing clears the canvas. Draw before it is painted to avoid
      // flickering while the library divider is dragged.
      if (textureReady) draw();
    }

    function contextLost(event: Event) {
      event.preventDefault();
      error = `The graphics context was lost. Switch to ${video ? "Original" : "Flat"} to view the media.`;
    }

    function contextRestored() {
      error = "";
      redraw();
    }

    const observer = new ResizeObserver(resize);
    observer.observe(canvas);
    resize();
    canvas.addEventListener("wheel", wheel, { passive: false });
    canvas.addEventListener("webglcontextlost", contextLost);
    canvas.addEventListener("webglcontextrestored", contextRestored);
    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      observer.disconnect();
      canvas.removeEventListener("wheel", wheel);
      canvas.removeEventListener("webglcontextlost", contextLost);
      canvas.removeEventListener("webglcontextrestored", contextRestored);
      if (video) for (const event of videoEvents) video.removeEventListener(event, videoFrame);
      coverMesh = null;
      photoMaterial = null;
      bottom?.dispose();
      texture.dispose();
      material.dispose();
      geometry.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
    };
  });
</script>

{#snippet angle(label: string, axis: "tilt" | "roll", limit: number, title: string)}
  <!-- The slider covers small fixes. The field also accepts a photo taken sideways or upside down. -->
  <label class="angle" {title}>
    <span>{label}</span>
    <input type="range" min="-30" max="30" step="0.1" value={current[axis]} aria-label={`${label} slider`}
      oninput={event => correct({ ...current, [axis]: event.currentTarget.valueAsNumber })} onkeydown={closeOnEscape} />
    <input type="number" min={-limit} max={limit} step="0.1" value={current[axis]} aria-label={`${label} in degrees`}
      onchange={event => enterAngle(event.currentTarget, axis, limit)} onkeydown={closeOnEscape} />
    <span aria-hidden="true">°</span>
  </label>
{/snippet}

{#snippet adjustment(label: string, name: keyof Adjustments, title: string)}
  {const limit = $derived(adjustmentLimits[name])}
  {const step = $derived(name === "exposure" ? 0.1 : 1)}
  <label class="angle" {title}>
    <span class="name">{label}</span>
    <input type="range" min={-limit} max={limit} {step} value={levels[name]} aria-label={`${label} slider`}
      oninput={event => adjust(name, event.currentTarget.valueAsNumber)} onkeydown={closeOnEscape} />
    <input type="number" min={-limit} max={limit} {step} value={levels[name]} aria-label={label}
      onchange={event => enterAdjustment(event.currentTarget, name)} onkeydown={closeOnEscape} />
  </label>
{/snippet}

{#snippet zoomControls()}
  <button onclick={() => zoom(10)} disabled={fov >= maxFov} aria-label="Zoom out" title="Zoom out">−</button>
  <button onclick={() => zoom(-10)} disabled={fov <= minFov} aria-label="Zoom in" title="Zoom in">+</button>
  <button class="reset" onclick={reset} title="Reset view (Home)">Reset view</button>
{/snippet}

<div class="panorama">
  <div class="stage">
    <canvas
      bind:this={canvas}
      class={{ dragging }}
      tabindex="0"
      aria-label={`Interactive 360-degree preview of ${name}. Drag or use arrow keys to look around. Scroll or pinch to zoom.`}
      onpointerdown={startDrag}
      onpointermove={moveDrag}
      onpointerup={endDrag}
      onpointercancel={endDrag}
      onlostpointercapture={endDrag}
      onkeydown={keydown}
    ></canvas>
    {#if loading || error}
      <div class="message" role={error ? "alert" : "status"}>{error || "Loading 360° viewer…"}</div>
    {:else if frame}
      <div class="frame" style:width={`${frame.width}px`} style:height={`${frame.height}px`}></div>
    {:else if correcting}
      <div class="guide horizon" style:top={`${horizonTop}px`}></div>
      <div class="guide front"></div>
    {:else if !covering && !adjusting}
      <div class="controls overlay" role="group" aria-label="360-degree view controls">
        {@render zoomControls()}
        {#if onCorrect}<button class={["reset", { active: !!correction }]} onclick={() => toggleCorrecting(true)} title={correction ? "This photo has its own front or horizon" : "Set the front of this photo and correct its horizon"}>Front & horizon…</button>{/if}
        {#if onCover}<button class={["reset", { active: !!cover }]} onclick={() => toggleCovering(true)} title={cover ? "The bottom of this photo is hidden" : "Hide the tripod or hand at the bottom of this photo"}>Hide bottom…</button>{/if}
        {#if onAdjust}<button class={["reset", { active: !!adjustments }]} onclick={() => toggleAdjusting(true)} title={adjustments ? "The exposure or colours of this photo are adjusted" : "Change the exposure, contrast and white balance of this photo"}>Adjust…</button>{/if}
        {#if onSave}<button class="reset" onclick={() => toggleFrame("16:9")} title="Frame this view and save it as a flat photo">Save view…</button>{/if}
      </div>
      {#if coverError}<div class="hint failed" role="alert" title={coverError}>{coverError}</div>
      {:else}<div class="hint">Drag to look around · Scroll to zoom</div>{/if}
    {/if}
  </div>
  {#if frame && !loading && !error}
    <div class="framing" role="group" aria-label="Save this view as a flat photo">
      <div class="controls" role="group" aria-label="Photo shape">
        {#each Object.keys(aspects) as Aspect[] as shape (shape)}
          <button class={["reset", { active: aspect === shape }]} aria-pressed={aspect === shape} onclick={() => setAspect(shape)}>{shape}</button>
        {/each}
      </div>
      <div class="controls" role="group" aria-label="360-degree view controls">{@render zoomControls()}</div>
      <div class="output">
        {#if output}<span title="Zoom out for a larger photo. The size follows the detail in the original.">{output[0]} × {output[1]} px</span>{/if}
        <button class="folder" disabled={saving} title={destination ? `Saving to ${destination}` : "Choose where to save"} onclick={onChooseDestination}>{destination ? destination.split("/").pop() || destination : "Choose folder…"}</button>
      </div>
      <div class="actions">
        <button class="secondary" onclick={() => toggleFrame(null)}>Close</button>
        <button class="primary" disabled={saving} onclick={save}>{saving ? "Saving…" : "Save photo"}</button>
      </div>
    </div>
  {:else if correcting && !loading && !error}
    <div class="framing" role="group" aria-label="Front and horizon">
      <button class="secondary" disabled={Math.abs(yaw) < 0.05} title="Make the centre of this view the centre of the panorama" onclick={useAsFront}>Use this view as front</button>
      <div class="angles">
        {@render angle("Tilt", "tilt", 90, "Raise or lower the scene at the front")}
        {@render angle("Roll", "roll", 180, "Turn the scene around the front")}
      </div>
      <div class="controls" role="group" aria-label="360-degree view controls">{@render zoomControls()}</div>
      <div class="actions">
        <button class="secondary" disabled={!correction} title="Return to the automatic front and horizon" onclick={resetCorrection}>Reset correction</button>
        <button class="primary" onclick={() => toggleCorrecting(false)}>Done</button>
      </div>
    </div>
  {:else if covering && !loading && !error}
    <div class="framing" role="group" aria-label="Hide the bottom">
      <div class="controls" role="group" aria-label="Cover">
        <button class={["reset", { active: coverStyle === "none" }]} aria-pressed={coverStyle === "none"} title="Show the bottom" onclick={() => onCover?.(null)}>None</button>
        <button class={["reset", { active: coverStyle === "blur" }]} aria-pressed={coverStyle === "blur"} title="Blur the bottom" onclick={() => onCover?.({ size: coverSize, logo: null })}>Blur</button>
        <button class={["reset", { active: coverStyle === "logo" }]} aria-pressed={coverStyle === "logo"} title="Show an image on top of the blur" onclick={useLogo}>Logo</button>
      </div>
      <div class="angles">
        <label class="angle" title="Width of the hidden part, seen from the camera">
          <span>Size</span>
          <input type="range" min={minCoverSize} max={maxCoverSize} step="1" value={coverSize} disabled={!cover}
            oninput={event => cover && onCover?.({ ...cover, size: event.currentTarget.valueAsNumber })} onkeydown={closeOnEscape} />
          <output>{coverSize}°</output>
        </label>
        {#if cover?.logo}<button class="folder" title={cover.logo} onclick={() => onChooseLogo?.(coverSize)}>{cover.logo.split("/").pop()} · Change…</button>{/if}
      </div>
      <div class="controls" role="group" aria-label="360-degree view controls">{@render zoomControls()}</div>
      <div class="actions"><button class="primary" onclick={() => toggleCovering(false)}>Done</button></div>
      {#if coverError}<p class="failed" role="alert">{coverError}</p>{/if}
    </div>
  {:else if adjusting && !loading && !error}
    <div class="framing" role="group" aria-label="Adjustments">
      <div class="angles adjustments">
        {@render adjustment("Exposure", "exposure", "Darken or brighten the photo, in stops")}
        {@render adjustment("Contrast", "contrast", "Bring light and dark tones closer together or further apart")}
        {@render adjustment("Temperature", "temperature", "Make the colours cooler or warmer")}
        {@render adjustment("Tint", "tint", "Make the colours greener or more magenta")}
      </div>
      <div class="controls" role="group" aria-label="360-degree view controls">{@render zoomControls()}</div>
      <div class="actions">
        {#if onCopyAdjustments}<button class="secondary" disabled={!otherSelected || copied} title={otherSelected ? "Replace the adjustments of the other photos selected in the library with these" : "Select other photos in the library to give them these adjustments"} onclick={onCopyAdjustments}>{!otherSelected ? "Copy to selected" : `${copied && adjustments ? "Copied" : "Copy"} to ${otherSelected} selected`}</button>{/if}
        <button class="secondary" disabled={!adjustments} title="Return to the original exposure and colours" onclick={() => onAdjust?.(null)}>Reset adjustments</button>
        <button class="primary" onclick={() => toggleAdjusting(false)}>Done</button>
      </div>
    </div>
  {/if}
</div>

<style>
  .panorama { display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0; background: #0c1016; }
  .stage { container-type: inline-size; position: relative; flex: 1; min-height: 0; overflow: hidden; }
  canvas { display: block; width: 100%; height: 100%; cursor: grab; touch-action: none; outline: none; }
  canvas.dragging { cursor: grabbing; }
  /* One of the two rings stands out on any photo. */
  .stage:has(canvas:focus-visible)::after { content: ""; position: absolute; inset: 0; box-shadow: inset 0 0 0 2px #a9c0ff, inset 0 0 0 4px #080b12cc; pointer-events: none; }
  .message { position: absolute; inset: 0; display: grid; place-content: center; text-align: center; padding: 24px; color: var(--text-secondary, #b0bbcc); background: var(--background, #11151b); }
  /* The outline and shade sit outside the frame, so everything inside it is saved. */
  .frame { position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%); outline: 1px solid #e6ebf4; box-shadow: 0 0 0 9999px #080b12a6; pointer-events: none; }
  .guide { position: absolute; background: #ffd479b3; box-shadow: 0 0 2px #000a; pointer-events: none; }
  .guide.horizon { left: 0; right: 0; height: 1px; }
  .guide.front { left: 50%; top: 0; bottom: 0; width: 1px; opacity: .45; }
  .controls { display: flex; border: 1px solid var(--border-strong, #536075); border-radius: 7px; background: var(--panel, #141b26ed); overflow: hidden; white-space: nowrap; }
  .overlay { position: absolute; bottom: 38px; left: 50%; transform: translateX(-50%); box-shadow: 0 2px 10px #0005; }
  /* Keep Orbit's own dark colours on top of photos, whatever the theme. */
  .overlay { --panel: initial; --control-hover: initial; --selected-strong: initial; --border-strong: initial; --text: initial; --focus: initial; }
  .controls button { border: 0; border-right: 1px solid var(--border-strong, #536075); min-width: 42px; height: 40px; background: transparent; font-size: 22px; color: var(--text, #e0e5ef); }
  .controls button:hover:not(:disabled) { background: var(--control-hover, #35445b); }
  .controls .reset { padding: 0 14px; font-size: 12px; font-weight: 600; }
  /* Fit every button beside the library in the smallest window. */
  @container (max-width: 540px) {
    .overlay button { min-width: 32px; }
    .overlay .reset { padding: 0 5px; font-size: 11px; }
  }
  .controls button:last-child { border-right: 0; }
  .controls button.active { background: var(--selected-strong, #384c70); color: var(--text, #e1ebff); }
  .framing { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border-top: 1px solid var(--border, #303844); background: var(--surface, #171c24); font-size: 12px; }
  .framing .controls button { height: 34px; }
  .angles { display: flex; flex-wrap: wrap; gap: 6px 16px; flex: 1; }
  .angle { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 190px; max-width: 320px; color: var(--text-secondary, #b9c5d8); }
  .angle input[type="range"] { flex: 1; min-width: 70px; accent-color: var(--accent, #a9c0ff); }
  .angle input[type="number"] { width: 62px; padding: 6px; border: 1px solid var(--border-strong, #415068); border-radius: 5px; background: var(--background, #11151b); color: var(--text, #e0e5ef); font: inherit; font-variant-numeric: tabular-nums; }
  .adjustments { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); flex-basis: 100%; }
  .adjustments .angle { min-width: 0; max-width: none; }
  .angle .name { width: 74px; }
  .angle output { min-width: 34px; text-align: right; font-variant-numeric: tabular-nums; }
  .framing p { flex-basis: 100%; margin: 0; overflow-wrap: anywhere; }
  .output { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; flex: 1; min-width: 110px; color: var(--text-secondary, #b9c5d8); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .folder { max-width: 100%; padding: 0; border: 0; background: transparent; color: var(--link, #9db7ff); font-size: 12px; overflow: hidden; text-overflow: ellipsis; }
  .folder:hover:not(:disabled) { text-decoration: underline; }
  .actions { display: flex; gap: 8px; margin-left: auto; }
  .secondary, .primary { padding: 8px 14px; border-radius: 5px; font-weight: 600; white-space: nowrap; }
  .secondary { background: var(--control, #242e3d); border: 1px solid var(--border-strong, #415068); color: var(--text, #d8dfe9); }
  .secondary:hover:not(:disabled) { background: var(--control-hover, #303e51); }
  .primary { background: var(--accent, #a9c0ff); border: 1px solid var(--accent, #a9c0ff); color: var(--on-accent, #152344); }
  .primary:hover:not(:disabled) { background: var(--accent-hover, #c2d1ff); }
  .hint { position: absolute; bottom: 8px; left: 50%; transform: translateX(-50%); padding: 3px 8px; border-radius: 4px; background: #080b12cc; color: #e6ebf4; font-size: 11px; white-space: nowrap; pointer-events: none; }
  .hint.failed { color: #ffb4a9; max-width: calc(100% - 24px); overflow: hidden; text-overflow: ellipsis; pointer-events: auto; }
  .failed { color: var(--error, #ffb4a9); }
</style>
