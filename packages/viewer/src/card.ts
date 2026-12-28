/** Whether a graphics card draws `context`, by the name the browser gives its renderer. */
export function drawnByCard(context: WebGLRenderingContext | WebGL2RenderingContext): boolean {
  const info = context.getExtension("WEBGL_debug_renderer_info");
  const name = String(context.getParameter(info?.UNMASKED_RENDERER_WEBGL ?? context.RENDERER));
  return !/swiftshader|llvmpipe|softpipe|software|basic render/i.test(name);
}
