/** Christmas only (christmas.css .santa-hat): sits on the back square of the Mark, in its 24x24 box.
 * Few, big shapes: it has to read as a Santa hat at 20 px. */
export function SantaHat() {
  return (
    <g className="santa-hat" transform="rotate(-12 8 4)">
      <path
        d="M1.2 3.2C1.8-2 5-6.9 9.6-8.4c4.9-1.6 9.6.9 11.2 5.8l-3 1.1c-1.1-2.3-2.7-3.2-4.4-2.7C14.7-2.3 15.4.1 15.4 3.2z"
        fill="#d8293f"
      />
      <path
        d="M13.4-4.2c-1.5.3-2.7 1-3.7 2.1C11.3-.6 12.3 1 12.4 3.2h3c0-3.1-.7-5.5-2-7.4z"
        fill="#a8182f"
      />
      <circle className="fur" cx="19.6" cy="-.4" r="2.7" />
      <rect className="fur" x="-.8" y="1.4" width="17.8" height="4.8" rx="2.4" />
    </g>
  );
}
