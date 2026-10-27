import { Fragment, memo, type ReactNode } from 'react';
import { parseTagged, type TaggedNode } from '../lib/tagged';

// Text goes through React as text nodes, never as HTML: nothing in a book can inject markup.

function renderNodes(nodes: TaggedNode[], prefix: string): ReactNode[] {
  return nodes.map((node, i) => {
    const key = `${prefix}${i}`;
    if (node.type === 'text') return <Fragment key={key}>{node.text}</Fragment>;
    if (node.type === 'empty') {
      if (node.name === 'br') return <br key={key} />;
      return (
        <span key={key} className="tg-x" title="Элемент оригинала: картинка, сноска, формула…" aria-label="элемент оригинала">
          ◆
        </span>
      );
    }
    const children = renderNodes(node.children, `${key}.`);
    switch (node.name) {
      case 'i':
        return <em key={key}>{children}</em>;
      case 'b':
        return <strong key={key}>{children}</strong>;
      case 'a':
        return (
          <span key={key} className="tg-link">
            {children}
          </span>
        );
      case 'sup':
        return <sup key={key}>{children}</sup>;
      case 'sub':
        return <sub key={key}>{children}</sub>;
      case 'u':
        return <u key={key}>{children}</u>;
      case 's':
        return <del key={key}>{children}</del>;
      default:
        return (
          <span key={key} className="tg-f">
            {children}
          </span>
        );
    }
  });
}

export const TaggedText = memo(function TaggedText({ text }: { text: string }) {
  return <>{renderNodes(parseTagged(text), '')}</>;
});
