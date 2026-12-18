;; Adapted from UserManager, copyright (c) 2019-2023 Sean Corfield.
;; Licensed under Apache-2.0; see ../../upstream/LICENSE and provenance.json.
(ns usermanager.app (:require [suss.wit :as wit] [suss.result :as result]))

(defprotocol Lifecycle (start [this]) (stop [this]))
(defrecord Database [db-spec datasource]
  Lifecycle
  (start [this] (if datasource this (assoc this :datasource db-spec)))
  (stop [this] (assoc this :datasource nil))
  #?(:clj clojure.lang.IFn :default IFn)
  #?(:clj (invoke [_] datasource) :default (-invoke [_] datasource)))

(defn unwrap [response] (result/unwrap! response))
(defn row-in [row]
  {:addressbook/id (:id row)
   :addressbook/first_name (:first-name row)
   :addressbook/last_name (:last-name row)
   :addressbook/email (:email row)
   :addressbook/department_id (:department-id row)})
(defn row-out [row]
  (wit/->User (:addressbook/id row) (:addressbook/first_name row)
              (:addressbook/last_name row) (:addressbook/email row)
              (:addressbook/department_id row)))
(defn patch-field [row key]
  (when (contains? row key) (wit/present (get row key))))
(defn patch-out [row]
  (wit/->Patch (patch-field row :addressbook/first_name)
               (patch-field row :addressbook/last_name)
               (patch-field row :addressbook/email)
               (:addressbook/department_id row)))

(defn get-departments [db]
  (vec (sort (fn [a b] (compare (:name a) (:name b)))
             (unwrap (usermanager.storage/departments (db))))))
(defn get-user-by-id [db id]
  (let [row (unwrap (usermanager.storage/get-user (db) id))]
    (when row (row-in row))))
(defn get-users [db]
  (let [departments (into {} (map (fn [row] [(:id row) (:name row)]) (get-departments db)))
        users (mapv row-in (unwrap (usermanager.storage/users (db))))]
    (vec (sort (fn [a b] (compare [(:addressbook/last_name a) (:addressbook/first_name a)]
                                  [(:addressbook/last_name b) (:addressbook/first_name b)]))
               (map (fn [row] (assoc row :department/name (get departments (:addressbook/department_id row))))
                    (filter (fn [row] (contains? departments (:addressbook/department_id row))) users))))))
(defn save-user [db user]
  (let [id (:addressbook/id user)
        values (patch-out (dissoc user :addressbook/id))]
    (if (and id (not (zero? id)))
      (unwrap (usermanager.storage/update-user (db) id values))
      (unwrap (usermanager.storage/insert-user (db) values)))))
(defn delete-user-by-id [db id] (unwrap (usermanager.storage/delete-user (db) id)))

(defn form-long [text]
  (if (or (nil? text) (= text "")) nil
      (let [value (parse-long text)]
        (if (nil? value) (throw (ex-info "Invalid form ID" {:kind :parse :message "Invalid form ID"})) value))))
(defn form-in [form]
  (reduce-kv (fn [row wire-key value]
               (let [key (get {:first-name :first_name :last-name :last_name :email :email} wire-key)]
                 (if (some? value) (assoc row key (wit/value value)) row)))
             {:id (:id form) :department_id (:department-id form)}
             (select-keys form [:first-name :last-name :email])))
(defn redirect [_] {:location "/user/list" :application/view :redirect})
(defn save [req]
  (swap! (get-in req [:application/component :changes]) inc)
  (-> req :params
      (select-keys [:id :first_name :last_name :email :department_id])
      (update :id form-long)
      (update :department_id form-long)
      (->> (reduce-kv (fn [m k v] (assoc! m (keyword "addressbook" (name k)) v)) (transient {}))
           (persistent!)
           (save-user (get-in req [:application/component :database]))))
  (redirect req))
(defn delete-by-id [req]
  (swap! (get-in req [:application/component :changes]) inc)
  (delete-user-by-id (get-in req [:application/component :database]) (get-in req [:params :id]))
  (redirect req))
(defn edit [req]
  (let [db (get-in req [:application/component :database])
        user (when-let [id (get-in req [:params :id])] (get-user-by-id db id))]
    (-> req (update :params assoc :user user :departments (get-departments db))
        (assoc :application/view :form))))
(defn list-users [req]
  (-> req (assoc-in [:params :users] (get-users (get-in req [:application/component :database])))
      (assoc :application/view :list)))
(defn reset-changes [req]
  (reset! (get-in req [:application/component :changes]) 0)
  (-> req (assoc-in [:params :message] "The change tracker has been reset.")
      (assoc :application/view :message)))

(def sessions (atom {}))
(defn open [path]
  (let [response (usermanager.storage/open path)]
    (when (result/ok? response)
      (let [handle (result/value response)]
        (swap! sessions assoc (usermanager.storage/key handle) (atom 0))))
    response))
(defn changes [handle] @(get @sessions (usermanager.storage/key handle)))
(defn close [handle]
  (let [key (usermanager.storage/key handle)]
    (swap! sessions dissoc key)
    #?(:clj (usermanager.storage/close! handle) :default (suss.resource/close! handle))
    key))
(defn render-page [req count]
  (let [params (:params req)]
    (wit/->View (:application/view req)
                (mapv (fn [row] (wit/->JoinedUser (row-out row) (:department/name row)))
                      (:users params []))
                (when (:user params) (row-out (:user params)))
                (:departments params []) count (:location req) (:message params))))
(defn request [handle value]
  (let [counter (get @sessions (usermanager.storage/key handle))
        db (start (map->Database {:db-spec handle}))
        base {:application/component {:database db :changes counter} :params {}}
        tag (nth value 0)]
    (try
      (let [req
            (case tag
              :list-users (list-users base)
              :edit-user (edit (assoc base :params {:id (nth value 1)}))
              :save-user (save (assoc base :params (form-in (nth value 1))))
              :delete-user (delete-by-id (assoc base :params {:id (nth value 1)}))
              :departments (-> base (assoc-in [:params :departments] (get-departments db))
                                (assoc :application/view :departments))
              :reset-changes (reset-changes base)
              :seed-department (do (unwrap (usermanager.storage/put-department (db) (nth value 1)))
                                   (assoc base :application/view :departments)))]
        (stop db)
        (result/ok (render-page req @counter)))
      (catch #?(:clj Exception :default :default) error
        (let [data (ex-data error)]
          (cond
            (= :suss.result/error (:type data)) (:result data)
            (= :parse (:kind data)) (result/err (wit/->Failure :parse (ex-message error)))
            :else (throw error)))))))
