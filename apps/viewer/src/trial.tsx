// The page's cards follow the background, dark over a dark one and light over a light one.
import { DRAWN, useBackground, useLook } from "@orbe/viewer";
import { useEffect } from "react";

export function Trial() {
  const look = useLook();
  const on = useBackground();
  const theme = look.id === "now" ? "dark" : look.id === "drawn" ? DRAWN[look.theme].theme : on.theme;
  useEffect(() => {
    document.documentElement.dataset.lookTheme = theme;
  }, [theme]);
  return null;
}
