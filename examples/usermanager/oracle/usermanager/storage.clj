;; Development-only deterministic persistence capability for the shared JVM app.
(ns usermanager.storage (:refer-clojure :exclude [key])
  (:require [suss.result :as result] [suss.wit :as wit]))
(def state (atom {:opened 0 :closed 0 :trace [] :sessions {}}))
(def initial (atom {:next-id 0 :users {} :departments {}}))
(defn before [operation]
  (swap! state update :trace conj operation)
  (when-let [message (:fail-next @state)]
    (swap! state dissoc :fail-next)
    (result/err (wit/->Failure :storage message))))
(defn key [db] db)
(defn open [_]
  (or (before "open")
      (let [id (:opened (swap! state update :opened inc))]
        (swap! state assoc-in [:sessions id] @initial)
        (result/ok id))))
(defn close! [db]
  (swap! state (fn [s] (-> s (update :closed inc) (update :sessions dissoc db)
                           (update :trace conj (str "close:" db)))))
  nil)
(defn users [db] (or (before "users") (result/ok (vec (vals (get-in @state [:sessions db :users]))))))
(defn departments [db] (or (before "departments") (result/ok (vec (vals (get-in @state [:sessions db :departments]))))))
(defn get-user [db id]
  (or (before "get-user") (result/ok (get-in @state [:sessions db :users id]))))
(defn put-department [db value]
  (or (before "put-department")
      (do (swap! state assoc-in [:sessions db :departments (:id value)] value) (result/ok))))
(defn apply-patch [row patch]
  (reduce-kv (fn [row key value]
               (if (= key :department-id) (assoc row key value)
                   (if (some? value) (assoc row key (wit/value value)) row))) row patch))
(defn insert-user [db patch]
  (or (before "insert-user")
      (when (nil? (:department-id patch)) (result/err (wit/->Failure :storage "department_id must not be null")))
      (let [id (inc (get-in @state [:sessions db :next-id]))
            row (apply-patch (wit/->User id nil nil nil nil) patch)]
        (swap! state (fn [s] (-> s (assoc-in [:sessions db :next-id] id) (assoc-in [:sessions db :users id] row))))
        (result/ok row))))
(defn update-user [db id patch]
  (or (before "update-user")
      (if-let [row (get-in @state [:sessions db :users id])]
        (if (nil? (:department-id patch))
          (result/err (wit/->Failure :storage "department_id must not be null"))
          (let [row (apply-patch row patch)]
            (swap! state assoc-in [:sessions db :users id] row) (result/ok row)))
        (result/ok nil))))
(defn delete-user [db id]
  (or (before "delete-user")
      (let [exists (contains? (get-in @state [:sessions db :users]) id)]
        (swap! state update-in [:sessions db :users] dissoc id) (result/ok exists))))
