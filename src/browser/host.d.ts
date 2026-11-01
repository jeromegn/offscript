interface UiNode { readonly __uiNode: unique symbol }
interface UiEvent {
    type: string; target: UiNode | null; currentTarget: UiNode | null;
    timestamp: number; x: number; y: number; deltaX: number; deltaY: number;
    width: number; height: number; pointerId: number; button: number; buttons: number;
    cancelable: boolean; checked: boolean; focused: boolean; value: string; key: string; code: string;
    shiftKey: boolean; ctrlKey: boolean; altKey: boolean; metaKey: boolean; repeat: boolean;
    defaultPrevented: boolean; preventDefault(): void;
}
declare const ui: {
    readonly root: UiNode;
    createElement(tag: string): UiNode;
    createTextNode(text: string): UiNode;
    appendChild(parent: UiNode, child: UiNode): void;
    insertBefore(parent: UiNode, child: UiNode, before: UiNode | null): void;
    removeChild(parent: UiNode, child: UiNode): void;
    setTextContent(node: UiNode, text: string): void;
    setAttribute(node: UiNode, key: string, value: string): void;
    removeAttribute(node: UiNode, key: string): void;
    setStyleProperty(node: UiNode, key: string, value: string): void;
    removeStyleProperty(node: UiNode, key: string): void;
    setControlText(node: UiNode, value: string): void;
    setControlChecked(node: UiNode, checked: boolean): void;
    focus(node: UiNode | null): void;
    scrollTo(node: UiNode, x: number, y: number): void;
    capturePointer(node: UiNode, pointerId: number): void;
    releasePointer(pointerId: number): void;
    getBounds(node: UiNode): {x:number; y:number; width:number; height:number} | null;
    release(node: UiNode): void;
    destroy(node: UiNode): void;
    on(node: UiNode, type: string, callback: (event: UiEvent) => void): () => void;
    requestAnimationFrame(callback: (timestamp: number) => void): void;
};
