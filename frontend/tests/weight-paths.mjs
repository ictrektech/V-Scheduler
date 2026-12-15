import {browserOperation} from '../src/gateway/playground-stream.js';

// The worker suite cannot measure the rendered layout. Exercise the real Rust
// view with the application styles in the browser harness document.
export async function checkWeightPaths() {
  const {instance} = await WebAssembly.instantiateStreaming(fetch('/frontend/src/gateway/playground-stream.wasm'));
  const render = browserOperation(instance, 'weight_layout');
  const fixture = document.createElement('main');
  fixture.dataset.view = 'weight_layout';
  const styles = document.createElement('style');
  styles.textContent = (await Promise.all(['style', 'node-telemetry', 'browser-shell', 'workspace'].map(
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
    fixture.className = 'shell';
    fixture.removeAttribute('data-view');
    fixture.innerHTML = `<button>Submit</button><div class="meter"><div></div></div>
      <div class="model-hub"><div data-view="model_downloads" class="model-downloads">
        <button class="primary" type="submit">Import</button><progress value="1" max="2"></progress>
      </div></div><div data-view="remote_ollama" class="remote-ollama-view"><progress></progress></div>`;
    for (const button of fixture.querySelectorAll('button')) {
      if (!getComputedStyle(button).backgroundImage.includes('rgb(53, 71, 183)')) throw Error('Primary button palette');
    }
    for (const progress of fixture.querySelectorAll('progress')) {
      if (getComputedStyle(progress).accentColor !== 'rgb(70, 94, 219)') throw Error('Progress palette');
    }
    if (!getComputedStyle(fixture.querySelector('.meter>div')).backgroundImage.includes('rgb(64, 85, 204)')) {
      throw Error('Task meter palette');
    }
  } finally {
    styles.remove();
    fixture.remove();
  }
}
