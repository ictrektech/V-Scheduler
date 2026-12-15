import {browserOperation} from '../src/gateway/playground-stream.js';

// The worker suite cannot measure the rendered layout. Exercise the real Rust
// view with the application styles in the browser harness document.
export async function checkWeightPaths() {
  const {instance} = await WebAssembly.instantiateStreaming(fetch('/frontend/src/gateway/playground-stream.wasm'));
  const render = browserOperation(instance, 'weight_layout');
  const fixture = document.createElement('main');
  fixture.dataset.view = 'weight_layout';
  const styles = document.createElement('style');
  styles.textContent = (await Promise.all(['style', 'browser-shell', 'workspace'].map(
    name => fetch('/frontend/src/' + name + '.css').then(response => response.text())
  ))).join('\n');
  fixture.innerHTML = render('{}').html;
  document.body.append(styles, fixture);
  try {
    for (const width of [1460, 640, 340]) {
      fixture.style.width = width + 'px';
      const rows = fixture.querySelectorAll('.weight-layout dl > div');
      let bottom = 0;
      if (rows.length !== 3) throw Error('Missing model source');
      for (const row of rows) {
        const bounds = row.getBoundingClientRect();
        const label = row.querySelector('dt').getBoundingClientRect();
        const path = row.querySelector('dd').getBoundingClientRect();
        if (bounds.top < bottom || path.width < 150 || row.scrollWidth > row.clientWidth + 1 ||
            (path.left < label.right && path.top < label.bottom) ||
            (width === 1460 && path.top !== label.top)) {
          throw Error('Overlapping or squeezed weight path at ' + width + ': ' + JSON.stringify([bounds,label,path,row.scrollWidth,row.clientWidth]));
        }
        bottom = bounds.bottom;
      }
    }
  } finally {
    styles.remove();
    fixture.remove();
  }
}
