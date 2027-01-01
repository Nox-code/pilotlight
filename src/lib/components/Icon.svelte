<script lang="ts" module>
  export type IconName =
    | 'dashboard'
    | 'monitor'
    | 'logs'
    | 'php'
    | 'settings'
    | 'play'
    | 'stop'
    | 'restart'
    | 'flame'
    | 'search'
    | 'x'
    | 'check'
    | 'alert'
    | 'folder'
    | 'external'
    | 'chevron'
    | 'download'
    | 'globe'
    | 'terminal'
    | 'plus'
    | 'bolt'
    | 'copy'
    | 'trash'
    | 'up'
    | 'down'
    | 'more'
    | 'pencil'
    | 'star'
    | 'database'
    | 'mail'
    | 'bell'
    | 'clock'
    | 'file'
    | 'history'
    | 'help'
    | 'shield'
    | 'checkup';

  // Stroke icons on a 24 grid; each entry is a list of path data strings.
  const paths: Record<IconName, string[]> = {
    dashboard: ['M4 4h7v9H4z', 'M13 4h7v5h-7z', 'M13 11h7v9h-7z', 'M4 15h7v5H4z'],
    monitor: ['M3 12h4l3-7 4 14 3-7h4'],
    logs: ['M5 4h14v16H5z', 'M8.5 9h7', 'M8.5 12.5h7', 'M8.5 16h4'],
    php: ['M12 3c3 4 6 6 6 10a6 6 0 0 1-12 0c0-2 1-3.5 2.5-5 .3 1.6 1 2.5 2 3 0-3 .3-5.5 1.5-8z'],
    settings: ['M4 7h10', 'M18 7h2', 'M4 17h2', 'M10 17h10', 'M16 4.5v5', 'M8 14.5v5'],
    play: ['M7 4.5v15l12-7.5z'],
    stop: ['M6 6h12v12H6z'],
    history: ['M4 12a8 8 0 1 0 2.6-5.9', 'M4 4v5h5', 'M12 8v4.5l3 2'],
    restart: ['M20 12a8 8 0 1 1-2.6-5.9', 'M20 4v5h-5'],
    flame: ['M12 2.5c.5 3.5 5.5 6 5.5 11a5.5 5.5 0 0 1-11 0c0-2 .8-3.4 2-4.5.2 1.4.8 2.2 1.7 2.7C10 8.5 10.8 5 12 2.5z'],
    search: ['M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13z', 'M16 16l4.5 4.5'],
    x: ['M6 6l12 12', 'M18 6L6 18'],
    plus: ['M12 5v14', 'M5 12h14'],
    bolt: ['M13 2.5L5 13.5h6l-1 8 8-11h-6z'],
    copy: ['M8 8h12v12H8z', 'M16 8V4H4v12h4'],
    trash: ['M4 7h16', 'M9 7V4h6v3', 'M6 7l1 13h10l1-13'],
    shield: ['M12 3l7.5 3v5.5c0 4.6-3.1 8.2-7.5 9.5-4.4-1.3-7.5-4.9-7.5-9.5V6z', 'M8.8 12.2l2.2 2.2 4.2-4.4'],
    checkup: ['M9 3.5h6v3.5H9z', 'M9 5H5v15.5h14V5h-4', 'M8.5 13.5l2.5 2.5 4.5-5'],
    up: ['M6 15l6-6 6 6'],
    down: ['M6 9l6 6 6-6'],
    check: ['M5 12.5l4.5 4.5L19 7.5'],
    alert: ['M12 3.5l9.5 16.5h-19z', 'M12 10v4.5', 'M12 17.2v.1'],
    folder: ['M3 6.5h6.5l2 2.5H21v10H3z'],
    external: ['M14 4h6v6', 'M20 4l-9 9', 'M18 14v6H4V6h6'],
    chevron: ['M9 5l7 7-7 7'],
    download: ['M12 4v11', 'M7.5 10.5l4.5 4.5 4.5-4.5', 'M5 19.5h14'],
    globe: [
      'M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18z',
      'M3.5 9h17',
      'M3.5 15h17',
      'M12 3c2.4 2.6 3.6 5.6 3.6 9s-1.2 6.4-3.6 9',
      'M12 3c-2.4 2.6-3.6 5.6-3.6 9s1.2 6.4 3.6 9',
    ],
    terminal: ['M4 5h16v14H4z', 'M7.5 9.5l3 2.5-3 2.5', 'M12.5 15h4'],
    more: ['M5 12h.01', 'M12 12h.01', 'M19 12h.01'],
    pencil: ['M4 20h4L19 9l-4-4L4 16z', 'M13.5 6.5l4 4'],
    clock: ['M12 3.5a8.5 8.5 0 1 0 0 17 8.5 8.5 0 0 0 0-17z', 'M12 7.5V12l3 2'],
    file: ['M6 3h8.5L19 7.5V21H6z', 'M14 3v5h5', 'M9 12.5h7', 'M9 16h7'],
    bell: ['M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 2h-15z', 'M10 20.5a2 2 0 0 0 4 0'],
    mail: ['M3.5 6h17v12h-17z', 'M3.5 6.5l8.5 6.5 8.5-6.5'],
    database: ['M5 6c0-1.4 3.1-2.5 7-2.5s7 1.1 7 2.5-3.1 2.5-7 2.5-7-1.1-7-2.5z', 'M5 6v12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5V6', 'M5 12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5'],
    help: ['M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18z', 'M9.5 9.6a2.5 2.5 0 1 1 3.6 2.2c-.7.4-1.1.9-1.1 1.7v.4', 'M12 17v.1'],
    star: ['M12 3.5l2.6 5.6 6 .6-4.5 4 1.3 6-5.4-3.1-5.4 3.1 1.3-6-4.5-4 6-.6z'],
  };
</script>

<script lang="ts">
  interface Props {
    name: IconName;
    size?: number;
    class?: string;
  }
  let { name, size = 18, class: klass = '' }: Props = $props();
</script>

<svg
  class={klass}
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.7"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#each paths[name] as d (d)}
    <path {d} />
  {/each}
</svg>
