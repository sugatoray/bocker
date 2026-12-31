// Draws the two mockups without a server or a library. A page holds its
// markup in <script type="text/x-mockup"> and its state in a Component:
//   {{name}}  a value from renderVals()
//   <sc-if value="{{flag}}">  and  <sc-for list="{{items}}" as="item">
// Only for these pages. The real interface doesn't use it.

class DCLogic {
  constructor(props) {
    this.props = props;
  }
  setState(change) {
    Object.assign(this.state, change);
    draw();
  }
}

let component;
let source;
const app = document.createElement('div');

// The HTML parser moves unknown elements out of tables, so table elements
// have other names until they are drawn.
const TABLE = 'table|thead|tbody|tfoot|tr|th|td|select|option';

function lookup(path, scope) {
  if (path === 'true' || path === 'false') return path === 'true';
  return path.split('.').reduce((value, key) => value?.[key], scope);
}

function fill(text, scope) {
  const whole = text.match(/^\{\{\s*([\w.$]+)\s*\}\}$/);
  if (whole) return lookup(whole[1], scope);
  return text.replace(/\{\{\s*([\w.$]+)\s*\}\}/g, (_, path) => lookup(path, scope) ?? '');
}

function children(from, scope) {
  return [...from.childNodes].flatMap((node) => build(node, scope));
}

function build(node, scope) {
  if (node.nodeType === Node.TEXT_NODE) return [document.createTextNode(fill(node.data, scope) ?? '')];
  if (node.nodeType !== Node.ELEMENT_NODE) return [];
  if (node.localName === 'sc-if') return fill(node.getAttribute('value'), scope) ? children(node, scope) : [];
  if (node.localName === 'sc-for') {
    const name = node.getAttribute('as');
    return (fill(node.getAttribute('list'), scope) ?? []).flatMap((item, $index) =>
      children(node, { ...scope, [name]: item, $index }),
    );
  }
  const element = document.createElementNS(node.namespaceURI, node.localName.replace(/^x-/, ''));
  element.append(...children(node, scope));
  for (const { name, value } of node.attributes) {
    const filled = fill(value, scope);
    if (name === 'ref') continue;
    if (name.startsWith('on')) element.addEventListener(name === 'onchange' ? 'input' : name.slice(2), filled);
    else if (name === 'value') element.value = filled ?? '';
    else if (typeof filled === 'boolean') element[name] = filled;
    else element.setAttribute(name, filled ?? '');
  }
  return [element];
}

const position = (element) => [...app.querySelectorAll('*')].indexOf(element);

function draw() {
  const active = position(document.activeElement);
  const caret = document.activeElement?.selectionStart;
  app.replaceChildren(...children(source, component.renderVals()));
  const again = active < 0 ? null : app.querySelectorAll('*')[active];
  again?.focus({ preventScroll: true });
  if (caret != null) again?.setSelectionRange?.(caret, caret);
}

function start(Component) {
  const template = document.createElement('template');
  template.innerHTML = document
    .querySelector('script[type="text/x-mockup"]')
    .textContent.replace(new RegExp(`<(/?)(${TABLE})(?=[\\s>])`, 'g'), '<$1x-$2');
  source = template.content;
  component = new Component(Object.fromEntries(new URLSearchParams(location.search)));
  document.body.append(app);
  draw();
}
