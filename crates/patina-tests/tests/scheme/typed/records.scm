;; Record types with a parameter, and what is known of a record without knowing its parameter.
;;
;; `box?` finds out that something is a box, but not what may be in it.  The type for that is `box`
;; without an argument, some box.  What one reads from it can be anything, and nothing can be
;; written into it.  How this comes out depends on where in the types of the fields the parameter
;; stands, and on whether the field can be changed: so here is a record for each case.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed records")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

;; There is no notation for records yet.  A line is (name changes? field ...): the types of the
;; fields can mention the record itself and its parameter A.
(define (with-record line names)
  (let* ((id (fresh (car line))) (A (fresh 'A)) (fields (cddr line))
         (names (cons (list (car line) 'type 1 (list 'rec id)) names))
         (inside (cons (list 'A 'type 0 (list 'var A)) names)))
    (define-name! id (list A) (map (lambda (t) (parse t inside)) fields)
      (map (lambda (t) (cadr line)) fields))
    names))
(define names
  (let next ((lines '((node #f A (U '() (node A))) (box #t A)
                      ;; not one of these can be changed
                      (row #f (List A Integer)) (rows #f (Listof A)) (maybe #f (U A #f))
                      (source #f (-> A)) (sink #f (-> A Integer)) (sinks #f (-> A * Integer))
                      (test #f (-> Any Boolean : A)) (yes #f (-> Any Boolean : A / Nothing))
                      (several #f (-> (Values A Integer))) (tagged #f (List 'var A))
                      (hold #f (-> (-> A Integer) Integer))
                      (keeper #f (box A)) (table #f (Vectorof A)) (step #f (-> (box A) (box A)))
                      ;; and these can
                      (row! #t (List A Integer)) (maybe! #t (U A #f)) (sink! #t (-> A Integer))
                      (test! #t (-> Any Boolean : A)) (keeper! #t (box A))))
             (names standard-types))
    (if (null? lines) names (next (cdr lines) (with-record (car lines) names)))))
(define (type t) (parse t names))
(define (ask! expected questions)
  (for-each (lambda (q) (test-equal (text q) expected (fits? (type (car q)) (type (cadr q)))))
            questions))

;; Each record is a record, and one of its own kind.
(for-each
 (lambda (name)
   (ask! #t (list (list (list name 'Integer) (list name 'Integer)) (list (list name 'Integer) name)
                  (list name name) (list name 'Record) (list (list name 'Integer) 'Any)))
   (ask! #f (list (list 'Record name) (list 'Any name)
                  (list (list name 'Integer) (if (eq? name 'box) 'node 'box)))))
 '(node box row rows maybe source sink sinks test yes several tagged hold keeper table step
   row! maybe! sink! test! keeper!))

(ask! #t
 '(;; what can only be read may be taken for something larger
   ((node Integer) (node Real)) ((node (node Integer)) (node (node Any))) ((rows 1) (rows Integer))
   ((source Integer) (source Any)) ((sink Any) (sink Integer)) ((several 1) (several Any))
   ((maybe #f) (maybe Integer))         ; the same set of records
   ((node (box Integer)) (node box)) ((box box) (box box))      ; one in which there is some box
   ;; so this is what can be read from some node, some row, ...
   (node (node Any)) (row (row Any)) (rows (rows Any)) (maybe (maybe Any)) (source (source Any))
   (several (several Any)) (tagged (tagged Any)) (sink (sink Nothing)) (sinks (sinks Nothing))
   (hold (hold Any))
   ;; its yes says nothing then, and its no neither
   (yes (yes Any))))

(ask! #f
 '(((node Any) (node Integer)) ((source Any) (source Integer)) (source (source Integer))
   (node (node Integer)) (row (row Integer)) (rows (rows Integer)) (maybe (maybe Integer))
   ((sink Integer) (sink Any)) (sink (sink Integer)) (sinks (sinks Integer))     ; it may get a "x"
   ;; its yes and its no would both have to be right, whatever it is a test for
   (test (test Any)) (test (test Nothing)) ((test 1) (test Integer))
   ;; what can be changed has to be the same
   ((box Integer) (box Real)) ((box Real) (box Integer)) (box (box Any)) (box (box Nothing))
   ((row! 1) (row! Integer)) ((sink! Any) (sink! Integer)) ((maybe! 1) (maybe! Integer))
   (row! (row! Any)) (maybe! (maybe! Any)) (sink! (sink! Nothing)) (test! (test! Nothing))
   ;; also what is only inside a field that cannot be changed
   ((keeper Integer) (keeper Any)) (keeper (keeper Any)) (keeper! (keeper! Any))
   ((table Integer) (table Any)) (table (table Any))
   ;; careful: nobody can make a (box Nothing) or a (row Nothing), and the library does not see it
   (step (step Nothing)) ((row Nothing) Nothing)
   ;; where some box is wanted, one can write another one
   ((box (box Integer)) (box box)) ((box Integer) (box box)) ((box Integer) (box (Vectorof box)))))

(for-each                               ; a, b, what is in both, what is in a and not in b
 (lambda (l)
   (let ((a (type (car l))) (b (type (cadr l))))
     (test-equal (text (list (car l) (cadr l)))
       (cddr l) (list (show (meet a b)) (show (minus a b))))))
 '(((node Real) (node Integer)    (node Integer) (node Real))
   ((node Integer) (node Real)    (node Integer) Nothing)
   (node (node Integer)    (node Integer) node) ((node Integer) node    (node Integer) Nothing)
   (Record box    box Record) ((U box node) box    box node)
   ((node Integer) (box Integer)    Nothing (node Integer))
   ;; one kind of record, with two types for its field: the library does not look for what is in
   ;; both, and says the first of the two
   ((box Integer) (box String)    (box Integer) (box Integer))
   ((box Integer) (Promiseof Integer)    Nothing (box Integer))
   ((Vectorof Integer) (box Integer)    Nothing (Vectorof Integer))))

;; A record and a type with a name can need each other.  The name of the record comes first then,
;; and what is in its fields last.
(let* ((id (fresh 'entry))
       (names (define-types '((define-type Exp (U Integer Symbol Table))
                              (define-type Table (Listof entry)))
                (cons (list 'entry 'type 0 (list 'rec id)) standard-types))))
  (define-name! id '() (map (lambda (t) (parse t names)) '(Symbol Exp)) '(#f #f))
  (test-equal "a table of expressions" '(#t #f Table)
    (map (lambda (t) (if (boolean? t) t (show t)))
         (list (fits? (parse '(List entry entry) names) (parse 'Exp names))
               (fits? (parse '(List entry Integer) names) (parse 'Exp names))
               (meet (parse 'Exp names) (parse '(U '() (Pairof Any Any)) names))))))

(for-each (lambda (l) (test-equal (text (car l)) (cadr l) (show (type (car l)))))
 '(((U (box Integer) Record) Record) ((U Record box) Record) ((U box node) (U box node))
   (box box) ((box box) (box box)) ((node (U Integer Symbol)) (node (U Integer Symbol)))))

(test-end)
