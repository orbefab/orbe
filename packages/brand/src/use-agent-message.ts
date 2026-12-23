import {
  type ChangeEvent,
  type FormEvent,
  type KeyboardEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import { agentMessage, type Idea } from "./message";

const NOTES = {
  ready: "",
  copied: "Copied. Now paste it into your agent.",
  selected: "The message is selected. Copy it, then paste it into your agent.",
};

/**
 * The message for the agent, with the visitor's words in it, and copying it. Put `formProps` on the
 * form, `inputProps` on its text box and `messageRef` on the element that shows the message. Where
 * the browser refuses to copy, the shown message is selected instead, and `note` says so. `block` is
 * the Block the message starts from.
 */
export function useAgentMessage(ideas: readonly [Idea, ...Idea[]], block?: string) {
  const first = ideas[0].text;
  const [typed, setTyped] = useState(first);
  const [note, setNote] = useState<keyof typeof NOTES>("ready");
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const messageRef = useRef<HTMLParagraphElement>(null);
  const justFocused = useRef(false);
  const message = agentMessage(typed, first, block);

  useEffect(() => {
    // Words typed before the page was ready, or that the browser put back.
    setTyped(inputRef.current?.value ?? "");
  }, []);

  const change = (text: string) => {
    setTyped(text);
    setNote("ready");
  };

  /** One of the page's own ideas gives way to the first key. */
  const selectIdea = () => {
    const input = inputRef.current;
    if (ideas.some(({ text }) => text === input?.value)) {
      input?.select();
    }
  };

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(message.before + message.idea + message.after);
      setNote("copied");
    } catch {
      if (messageRef.current) {
        window.getSelection()?.selectAllChildren(messageRef.current);
      }
      setNote("selected");
    }
  };

  return {
    typed,
    message,
    messageRef,
    note: NOTES[note],
    pick: (text: string) => {
      if (inputRef.current) {
        inputRef.current.value = text;
      }
      change(text);
    },
    formProps: {
      onSubmit: (event: FormEvent) => {
        event.preventDefault();
        void copy();
      },
    },
    inputProps: {
      ref: inputRef,
      defaultValue: first,
      placeholder: first,
      onChange: (event: ChangeEvent<HTMLTextAreaElement>) => change(event.target.value),
      onFocus: () => {
        justFocused.current = true;
        selectIdea();
      },
      onClick: () => {
        // The click that focuses the box also puts the caret in it, which drops the selection.
        if (justFocused.current) {
          selectIdea();
        }
        justFocused.current = false;
      },
      onKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => {
        if (event.key === "Enter" && !event.nativeEvent.isComposing) {
          event.preventDefault();
          event.currentTarget.form?.requestSubmit();
        }
      },
    },
  };
}
