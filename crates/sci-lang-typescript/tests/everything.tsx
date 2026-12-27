import React, { useState } from "react";

export const List = <T,>({ items, render }: Props<T>): JSX.Element => {
  const [open, setOpen] = useState<boolean>(false);
  return (
    <Select<T> items={items} onChange={(x: T) => setOpen(!open)} url="?a=1&b=2">
      Q & A &nbsp; {items.map((i) => <li key={i.id}>{render(i)}</li>)}
      {open && <motion.div {...rest} />}
    </Select>
  );
};
