<script lang="ts">
  import { onMount } from "svelte";
  import {
    Mesh, MeshBasicMaterial, PerspectiveCamera, Scene, SphereGeometry,
    RepeatWrapping, SRGBColorSpace, TextureLoader, Vector3, WebGLRenderer,
  } from "three";

  let { url, name }: { url: string; name: string } = $props();

  const defaultFov = 70;
  const minFov = 25;
  const maxFov = 100;
  let canvas: HTMLCanvasElement;
  let yaw = 0;
  let pitch = 0;
  let fov = $state(defaultFov);
  const pointers = new Map<number, { x: number; y: number }>();
  let dragging = $state(false);
  let loading = $state(true);
  let error = $state("");
  let redraw = () => {};

  function look(dx: number, dy: number) {
    yaw = (yaw + dx) % 360;
    pitch = Math.max(-90, Math.min(90, pitch + dy));
    redraw();
  }

  function zoom(delta: number) {
    fov = Math.max(minFov, Math.min(maxFov, fov + delta));
    redraw();
  }

  function reset() {
    yaw = 0;
    pitch = 0;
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
      const degreesPerPixel = fov / Math.max(1, canvas.clientHeight);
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
      default: return;
    }
    event.preventDefault();
  }

  onMount(() => {
    let renderer: WebGLRenderer;
    try {
      renderer = new WebGLRenderer({ canvas, antialias: false });
    } catch {
      loading = false;
      error = "WebGL is unavailable. Switch to Flat to view the panorama.";
      return;
    }

    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    const scene = new Scene();
    const camera = new PerspectiveCamera(defaultFov, 1, 0.01, 10);
    // Turn the sphere inside out and put the middle of the JPEG straight ahead.
    const geometry = new SphereGeometry(1, 96, 64);
    geometry.scale(-1, 1, 1);
    const material = new MeshBasicMaterial();
    const sphere = new Mesh(geometry, material);
    sphere.rotation.y = -Math.PI / 2;
    scene.add(sphere);
    const direction = new Vector3();
    let disposed = false;
    let frame = 0;
    let textureReady = false;

    redraw = () => {
      if (disposed || frame || !textureReady) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        const azimuth = yaw * Math.PI / 180;
        // Avoid the singular up-vector when looking exactly at either pole.
        const elevation = Math.max(-89.99, Math.min(89.99, pitch)) * Math.PI / 180;
        direction.set(
          Math.cos(elevation) * Math.sin(azimuth),
          Math.sin(elevation),
          -Math.cos(elevation) * Math.cos(azimuth),
        );
        camera.lookAt(direction);
        camera.fov = fov;
        camera.updateProjectionMatrix();
        renderer.render(scene, camera);
      });
    };

    const texture = new TextureLoader().load(url, (loaded) => {
      if (disposed) return;
      loaded.colorSpace = SRGBColorSpace;
      loaded.wrapS = RepeatWrapping;
      material.map = loaded;
      material.needsUpdate = true;
      textureReady = true;
      loading = false;
      redraw();
    }, undefined, () => {
      if (disposed) return;
      loading = false;
      error = "Could not load the panorama texture.";
    });

    function resize() {
      const width = Math.max(1, canvas.clientWidth);
      const height = Math.max(1, canvas.clientHeight);
      renderer.setSize(width, height, false);
      camera.aspect = width / height;
      redraw();
    }

    function contextLost(event: Event) {
      event.preventDefault();
      error = "The graphics context was lost. Switch to Flat to view the panorama.";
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
      texture.dispose();
      material.dispose();
      geometry.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
    };
  });
</script>

<div class="panorama">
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
  {:else}
    <div class="controls" aria-label="360-degree view controls">
      <button onclick={() => zoom(10)} disabled={fov >= maxFov} aria-label="Zoom out" title="Zoom out">−</button>
      <button onclick={() => zoom(-10)} disabled={fov <= minFov} aria-label="Zoom in" title="Zoom in">+</button>
      <button class="reset" onclick={reset} title="Reset view (Home)">Reset view</button>
    </div>
    <div class="hint">Drag to look around · Scroll to zoom</div>
  {/if}
</div>

<style>
  .panorama { position: relative; width: 100%; height: 100%; min-height: 0; overflow: hidden; background: #0c1016; }
  canvas { display: block; width: 100%; height: 100%; cursor: grab; touch-action: none; outline: none; }
  canvas.dragging { cursor: grabbing; }
  canvas:focus-visible { outline: 2px solid #a9c0ff; outline-offset: -2px; }
  .message { position: absolute; inset: 0; display: grid; place-content: center; text-align: center; padding: 24px; color: #b0bbcc; background: #11151b; }
  .controls { position: absolute; display: flex; bottom: 38px; left: 50%; transform: translateX(-50%); border: 1px solid #536075; border-radius: 7px; background: #141b26ed; overflow: hidden; box-shadow: 0 2px 10px #0005; white-space: nowrap; }
  .controls button { border: 0; border-right: 1px solid #536075; min-width: 42px; height: 40px; background: transparent; font-size: 22px; color: #e0e5ef; }
  .controls button:hover:not(:disabled) { background: #35445b; }
  .controls .reset { border: 0; padding: 0 14px; font-size: 12px; font-weight: 600; }
  .hint { position: absolute; bottom: 10px; left: 50%; transform: translateX(-50%); color: #e6ebf4; text-shadow: 0 1px 3px #000; font-size: 11px; white-space: nowrap; pointer-events: none; }
</style>
