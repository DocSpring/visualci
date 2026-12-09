/**
 * A page translated by the browser (Edge's and Chrome's built-in translators, as for a visitor reading VisualCI in
 * Chinese) has its text nodes moved into `<font>` wrappers React doesn't know about. React's next update then inserts
 * before or removes a node that's no longer a child where it left it, and the DOM throws ("Failed to execute
 * 'insertBefore' on 'Node'"), which takes the page down (Sentry VISUALCI-PROD-JS-3, 9 Dec 2026, a public build page).
 * With these guards, an update that finds its node moved skips that one node, and the page carries on, translated.
 * The workaround React's maintainers give for it (facebook/react#11538).
 */
export function guardTranslatedDom(proto: Node = Node.prototype) {
  const removeChild = proto.removeChild
  const insertBefore = proto.insertBefore
  proto.removeChild = function <T extends Node>(this: Node, child: T): T {
    if (child.parentNode !== this) return child
    return removeChild.call(this, child) as T
  }
  proto.insertBefore = function <T extends Node>(this: Node, node: T, reference: Node | null): T {
    if (reference && reference.parentNode !== this) return node
    return insertBefore.call(this, node, reference) as T
  }
}
