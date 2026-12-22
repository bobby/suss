(ns relay.browser
  (:require [host] [trace.model :as model] [trace.screen :as screen]))

;; Browser-native asynchronous operations for the same model and UI.
(defonce active (atom nil))
(defonce paused (atom false))
(defn stop []
  (when-let [controller @active]
    (reset! active nil)
    (.abort controller)
    (host/set-text "state" "Stopped"))
  (reset! paused false)
  (host/set-text "pause" "Pause"))

(defn inspect [text]
  (stop)
  (let [data (model/parse text)]
    (screen/prepare (:rows data))
    (screen/ready data)))

(defn replay [controller data i]
  (when (= @active controller)
    (let [rows (:rows data) n (count rows)]
      (if (= i n)
        (do (screen/ready data) (reset! active nil))
        (let [end (if @paused i (min n (+ i 4)))]
          (when (> end i)
            (screen/display (subvec rows 0 end))
            (host/set-text "state" (str "Replaying · " end " / " n)))
          (js/setTimeout #(replay controller data end) 250))))))

(defn load-trace [animate]
  (stop)
  (let [controller (js/AbortController.)]
    (reset! active controller)
    (host/set-text "state" "Loading…")
    (-> (js/fetch "./sample.tsv" #js {:signal (.-signal controller)})
        (.then (fn [response]
                 (if (.-ok response) (.text response)
                     (throw (js/Error. (str "HTTP " (.-status response)))))))
        (.then (fn [text]
                 (when (= controller @active)
                   (let [data (model/parse text)]
                     (screen/prepare (:rows data))
                     (if animate
                       (replay controller data 0)
                       (do (screen/ready data) (reset! active nil)))))))
        (.catch (fn [e]
                  (when (= controller @active)
                    (host/set-text "state" (str (.-message e) " · Retry replay"))
                    (reset! active nil)))))))

(defn control [key]
  (case key
    "replay" (load-trace true)
    "stop" (stop)
    "pause" (when @active
              (if (swap! paused not)
                (do (host/set-text "pause" "Resume") (host/set-text "state" "Paused"))
                (host/set-text "pause" "Pause")))
    (screen/navigate key)))

(aset js/window "relayInspect" inspect)
(aset js/window "relayControl" control)
(aset js/window "relayStart" #(load-trace false))
