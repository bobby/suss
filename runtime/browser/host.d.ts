type Options = {
  elements?: Record<string, HTMLElement>;
  requests?: Record<string, string | URL>;
  log?: (message: string) => void;
  timers?: boolean;
  eventLimit?: number;
};
type Dom = {
  "suss:browser/dom@0.1.0": {
    setText(name: string, text: string): void;
    value(name: string): string;
  };
  "suss:browser/events@0.1.0": {
    listen(name: string, event: string): number;
    next(id: number, signal?: AbortSignal): Promise<string | undefined>;
    close(id: number): void;
  };
};
type Network = {
  "suss:browser/requests@0.1.0": {
    open(name: string): number;
    read(id: number, signal?: AbortSignal): Promise<{tag: "ok", val: string | undefined} | {tag: "err", val: string}>;
    close(id: number): void;
  };
};
type Clock = {
  "wasi:clocks/types@0.3.1": {};
  "wasi:clocks/monotonic-clock@0.3.1": {
    now(): bigint;
    getResolution(): bigint;
    waitFor(duration: bigint, signal?: AbortSignal): Promise<void>;
    waitUntil(mark: bigint, signal?: AbortSignal): Promise<void>;
  };
};
type Logging = { "suss:browser/console@0.1.0": { log(message: string): void } };
export declare function createBrowserHost<const T extends Options>(options: T): {
  imports: (T extends {elements: object} ? Dom : {}) &
    (T extends {requests: object} ? Network : {}) &
    (T extends {log: Function} ? Logging : {}) &
    (T extends {timers: true} ? Clock : {});
  stop(): void;
  counts(): { subscriptions: number; requests: number; timers: number };
};
