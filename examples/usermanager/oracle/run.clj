(require '[clojure.data.json :as json] '[clojure.string :as str]
         '[suss.wit :as wit] '[suss.result :as result]
         '[usermanager.storage :as storage] '[usermanager.app :as app])
(defn field [form key] (when (contains? form key) (wit/present (get form key))))
(defn request [input]
  (case (:op input)
    "list-users" [:list-users]
    "departments" [:departments]
    "reset-changes" [:reset-changes]
    "seed-department" [:seed-department (wit/->Department (:id input) (:name input))]
    "edit-user" [:edit-user (:id input)]
    "delete-user" [:delete-user (:id input)]
    "save-user" (let [form (:form input)]
                  [:save-user (wit/->Form (:id form) (field form :first_name)
                                          (field form :last_name) (field form :email)
                                          (:department_id form))])))
(defn normalized [value]
  (cond
    (map? value) (into {} (map (fn [[key value]] [(str/replace (name key) "-" "_") (normalized value)]) value))
    (keyword? value) (str/capitalize (name value))
    (result/ok? value) {"Ok" (normalized (result/value value))}
    (result/err? value) {"Err" (normalized (result/value value))}
    (vector? value) (mapv normalized value)
    :else value))
(let [scenario (json/read-str (slurp (first *command-line-args*)) :key-fn keyword)
      _ (reset! storage/initial {:next-id (:next_id scenario) :users {} :departments {}})
      db (app/unwrap (app/open ":memory:"))]
  (doseq [input (:operations scenario)]
    (when-let [message (:fail_next input)] (swap! storage/state assoc :fail-next message))
    (let [result (app/request db (request input))]
      (println (json/write-str {:result (normalized result) :changes (app/changes db) :trace (:trace @storage/state)}))))
  (app/close db)
  (binding [*out* *err*] (println (json/write-str {:clojure (clojure-version) :opened (:opened @storage/state) :closed (:closed @storage/state)}))))
