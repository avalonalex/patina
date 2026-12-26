;; How types are written: `parse`, `show` and `define-types` of `(patina typed types)`.
;;
;; A type that is written, read and written again looks the same, or simpler.  One that makes no
;; sense is an error, and with the error comes the part that is wrong.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed notation")

(define names
  (define-types
   '((define-type Exp (U Integer (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
     (define-type (Chain A) (U '() (Pairof A (Chain A))))
     (define-type (Stack A)))           ; nothing but the name is known
   standard-types))
(define (again t) (show (parse t names)))
(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

;; ---- Written, read and written again

(for-each
 (lambda (t) (test-equal (text t) t (again t)))
 '(Any Nothing Integer Natural Byte Fraction Rational Float Real Complex Number Boolean Char String
   Symbol Bytevector Eof Void Port Error Procedure Vector Record Other Environment
   #t #f '() 'tea 0 -7
   (U 'a 'b) (U 0 1) (U Integer String) (U #f Integer) (U Boolean '()) (U Real 'none)
   (U 256 Byte) (U -1 Byte) (U -1 Natural)
   (Pairof Integer String) (Pairof 'a (Pairof 'b Integer)) (Pairof Any (Listof Any))
   (List ': 'Integer) (U ': '->)        ; : is a mark in types, and a symbol like any other
   (List Integer) (List 'add Integer Integer) (Listof Integer) (Listof (U Integer Symbol))
   (Vectorof Integer) (Vectorof Nothing) (Parameterof Any) (Promiseof (Listof Integer))
   (-> Integer) (-> Integer Integer String) (-> (-> Integer Integer) Integer)
   (-> Integer * Integer) (-> String Any * Void)
   (-> (Values Integer String)) (-> Integer (Values))
   (-> Any Boolean : Integer) (-> Any Any : Integer / Natural) (-> Any Integer Any : 'a / Nothing)
   (-> Any * Boolean) (-> Any Any * Boolean : Symbol) (-> Any Boolean : (All (A) (-> A A)))
   (case-> (-> Integer Integer) (-> Symbol Symbol))
   (All (A) (-> A A)) (All (A B) (-> (-> A B) (Listof A) (Listof B)))
   (All (A) (-> A (All (B) (-> B (Pairof A B)))))
   Exp (Listof Exp) (Chain Integer) (Chain (Chain Exp)) (Stack Integer) Stack))

(for-each
 (lambda (l)
   (define simpler (cadr l))
   (test-equal (text (car l)) simpler (again (car l)))
   (test-equal (text simpler) simpler (again simpler)))
 '((Null '()) ('5 5) ('#t #t) ((quote ()) '()) ((List) '())
   ((U) Nothing) ((U Integer) Integer) ((U Integer Any) Any) ((U (U 'a 'b) (U 'b 'c)) (U 'a 'b 'c))
   ((U 1 Integer 'a Symbol) (U Integer Symbol)) ((U Natural Byte 7 -7) (U Natural -7))
   ((U 0 Natural) Natural) ((U 0 Byte) Byte) ((U Byte 255) Byte)
   ((U #t #f) Boolean) ((U #f Integer #t) (U Boolean Integer))
   ((U '() (Pairof Any Any) Number Boolean Char String Symbol Vector Bytevector Procedure Record Eof
       Void Port Error Other)
    Any)                                ; that is all there is
   ((U Integer Fraction) Rational) ((U Float Rational) Real) ((U Complex Real) Number)
   ((U Procedure (-> Integer)) Procedure) ((U (Vectorof Integer) Vector) Vector)
   ((U (Pairof 1 'a) (Pairof Integer Symbol)) (Pairof Integer Symbol))
   ((U '() (Listof Integer)) (Listof Integer)) ((U (List Integer) (Listof Real)) (Listof Real))
   ((U (Listof Integer) (Listof Real)) (Listof Real))
   ((U (List #t 1) (Listof (U Boolean Integer))) (Listof (U Boolean Integer)))
   ((Pairof Integer '()) (List Integer)) ((Pairof 'a (List 'b)) (List 'a 'b))
   ;; no value is in Nothing, so there is no such pair
   ((Pairof Integer Nothing) Nothing) ((List Integer Nothing) Nothing) ((Listof Nothing) '())
   ((U Integer (Pairof Nothing Any)) Integer)
   ((-> Any Boolean : Integer / Integer) (-> Any Boolean : Integer))
   ((All (A) (All (B) (-> A B))) (All (A B) (-> A B))) ((All (A) (U (-> A A))) (All (A) (-> A A)))
   ((All (A) (case-> (-> A) (-> A A))) (case-> (All (A) (-> A)) (All (A) (-> A A))))
   ;; the inner A is the one that counts, and two in one All need two names
   ((All (A) (All (A) (-> A A))) (All (A A2) (-> A2 A2)))
   ((All (A A2) (All (A) (-> A A A2))) (All (A A2 A3) (-> A3 A3 A2)))))

;; (K B) begins with an All (B), and this is another B.  They are told apart when both can be seen.
(let ((names (append (map (lambda (B) (list B 'type 0 (list 'var (fresh B)))) '(B B3))
                     (define-types '((define-type (K A) (U #f (All (B) (-> A B))))
                                     (define-type B2 (U Integer (List B2))))
                                   names))))
  (define (behind t) (show (minus (parse t names) (parse #f names))))
  (test-equal "one B" '(All (B) (-> Integer B)) (behind '(K Integer)))
  (test-equal "two Bs" '(All (B2) (-> B B2)) (behind '(K B)))
  (test-equal "B, B2 and B3 are taken" '(All (B4) (-> (List B B2 B3) B4))
    (behind '(K (List B B2 B3))))
  (test-equal "and it is still one type" #t
    (let ((names (cons (list 'Found 'type 0 (minus (parse '(K B) names) (parse #f names))) names)))
      (fits? (parse '(U #f Found) names) (parse '(K B) names)))))

;; ---- What makes no sense

(define-syntax refused                  ; the message and the part that is wrong, or #f
  (syntax-rules ()
    ((_ expression)
     (guard (e ((error-object? e) (cons (error-object-message e) (error-object-irritants e))))
       expression #f))))

(for-each
 (lambda (l) (test-equal (text (car l)) (cdr l) (refused (parse (car l) names))))
 '((Strnig "there is no type with this name:" Strnig)
   ((-> Integer (Listof (U Symbol Strnig))) "there is no type with this name:" Strnig)
   ((Strnig Integer) "there is no type with this name:" Strnig)
   ((-> A A)
    "there is no type with this name (for any type, write (All (A) (-> ...)) or (define-type (name A) ...)):"
    A)
   ((-> * Integer) "this word is no type by itself:" *)
   ((Listof U) "this word is no type by itself:" U)
   ((-> List Integer)
    "a list of any length is a (Listof A), and one with two elements is a (List A B), but this is no type by itself:"
    List)
   ((Integer -> Integer) "the arrow comes first, as in (-> Integer String):" (Integer -> Integer))
   ((U Integer (-> Integer -> String))
    "the arrow comes first, as in (-> Integer String):" (-> Integer -> String))
   ((U Integer / String) "this word is no type by itself:" /)
   ((Listof) "this name takes 1 type, and gets 0:" (Listof))
   (Listof "this name takes 1 type, and gets 0:" Listof)
   ((Pairof Integer) "this name takes 2 types, and gets 1:" (Pairof Integer))
   ((Integer Integer) "this name takes 0 types, and gets 1:" (Integer Integer))
   ((Exp Integer) "this name takes 0 types, and gets 1:" (Exp Integer))
   ((Listof Chain) "this name takes 1 type, and gets 0:" Chain)
   ("tea" "this is not a type:" "tea")
   (0.5 "this is not a type:" 0.5)
   ((quote a b) "this is not a type:" (quote a b))
   ('(1 2) "this is not a type:" '(1 2))
   (((Listof Integer) Integer) "this is not a type:" ((Listof Integer) Integer))
   ((Integer . String) "a type is a list, and this ends with a dot and something else:"
                       (Integer . String))
   ((x : Integer where (< x 3)) "types with names and conditions in them are not there yet:"
                                (x : Integer where (< x 3)))
   ((->) "the last type in it is that of the result, and there is none:" (->))
   ((-> Integer *) "the last type in it is that of the result, and there is none:" (-> Integer *))
   ((-> Integer * Real Real) "after the * comes the type of the result, and nothing else:"
                             (-> Integer * Real Real))
   ((-> Boolean : Integer) "this tests its first argument, and takes none:" (-> Boolean : Integer))
   ((-> Any Boolean :) "after the : I want one type, or two with a / between them:"
                       (-> Any Boolean :))
   ((-> Any Boolean : Integer Real) "after the : I want one type, or two with a / between them:"
                                    (-> Any Boolean : Integer Real))
   ((-> Any Boolean : 1 - 2) "after the : I want one type, or two with a / between them:"
                             (-> Any Boolean : 1 - 2))
   ((All (A) Integer) "All is for the type of a procedure:" (All (A) Integer))
   ((All A (-> A A)) "I want (All (A ...) type), with different names:" (All A (-> A A)))
   ((All (A B B) (-> A B)) "I want (All (A ...) type), with different names:"
                           (All (A B B) (-> A B)))
   ((All (1) (-> 1)) "I want (All (A ...) type), with different names:" (All (1) (-> 1)))
   ((All (A) (-> A) A) "I want (All (A ...) type), with different names:" (All (A) (-> A) A))
   ((case->) "case-> takes types that begin with ->, one or more:" (case->))
   ((case-> Integer) "case-> takes types that begin with ->, one or more:" (case-> Integer))
   ((All (A U) (-> A U)) "this word has a meaning in types already, and cannot be a name:" U)
   ((All (A Exp) (-> A Exp)) "this is a type already, so the variable needs another name:" Exp)
   ((All (Integer) Integer) "this is a type already, so the variable needs another name:" Integer)
   ((Listof (Values Integer Integer)) "here is a place for exactly one value:"
                                      (Values Integer Integer))
   ((-> (Values Integer Integer) Integer) "here is a place for exactly one value:"
                                          (Values Integer Integer))
   ;; its answer has to be true or false
   ((-> Any (Values) : Integer) "here is a place for exactly one value:" (Values))
   ((-> Any (U #f (Values 1 2)) : Integer) "here is a place for exactly one value:"
                                           (U #f (Values 1 2)))))

;; Of several things that are wrong the first one is named, on every system.
(test-equal "the first" '("there is no type with this name:" One)
  (refused (parse '(List One Two (-> Three Four)) names)))

;; ---- Definitions

(for-each
 (lambda (l) (test-equal (text (car l)) (cdr l) (refused (define-types (car l) names))))
 '((((define-type "T" Integer))
    "I want (define-type name type) or (define-type (name A ...) type):" (define-type "T" Integer))
   (((define-type (T A B B) (List A)))
    "I want (define-type name type) or (define-type (name A ...) type):"
    (define-type (T A B B) (List A)))
   (((define-type (T . A) (List A)))
    "I want (define-type name type) or (define-type (name A ...) type):"
    (define-type (T . A) (List A)))
   (((define-type . T))
    "I want (define-type name type) or (define-type (name A ...) type):" (define-type . T))
   (((define T Integer))
    "I want (define-type name type) or (define-type (name A ...) type):" (define T Integer))
   (((define-type T Integer String))
    "I want (define-type name type) or (define-type (name A ...) type):"
    (define-type T Integer String))
   (((define-type (List A) (Vectorof A)))
    "this word has a meaning in types already, and cannot be a name:"
    List (define-type (List A) (Vectorof A)))
   (((define-type (T *) (Vectorof *)))
    "this word has a meaning in types already, and cannot be a name:"
    * (define-type (T *) (Vectorof *)))
   (((define-type (T Integer) (Listof Integer)))
    "this is a type already, so the variable needs another name:"
    Integer (define-type (T Integer) (Listof Integer)))
   (((define-type (T T2) (Listof T2)) (define-type T2 String))
    "this is a type already, so the variable needs another name:"
    T2 (define-type (T T2) (Listof T2)))
   (T "I want a list of definitions:" T)
   ((define-type T Integer)
    "I want (define-type name type) or (define-type (name A ...) type):" define-type)
   (((define-type T Integer) . 5) "I want a list of definitions:" ((define-type T Integer) . 5))
   (((define-type T Integer) (define-type U2 String) (define-type T String))
    "one of these names is defined twice:" (T U2 T))
   ;; If only a part is wrong, the definition comes too: the same word can be right in another one.
   (((define-type (Chain A) (U '() (Pairof A (Chain A)))) (define-type T (Listof A)))
    "there is no type with this name (for any type, write (All (A) (-> ...)) or (define-type (name A) ...)):"
    A (define-type T (Listof A)))
   (((define-type T (Listof Strnig)))
    "there is no type with this name:" Strnig (define-type T (Listof Strnig)))
   (((define-type (T A) (U '() (Pairof A T))))
    "this name takes 1 type, and gets 0:" T (define-type (T A) (U '() (Pairof A T))))
   (((define-type T (Values Integer Integer)))
    "here is a place for exactly one value:"
    (Values Integer Integer) (define-type T (Values Integer Integer)))
   ;; Nobody can say what is in these.
   (((define-type T T)) "this type is defined by nothing but itself:" (define-type T T))
   (((define-type T (U Integer T)))
    "this type is defined by nothing but itself:" (define-type T (U Integer T)))
   (((define-type S (U Integer T)) (define-type T (U String S)))
    "this type is defined by nothing but itself:" (define-type S (U Integer T)))
   (((define-type (Id A) A) (define-type T (Id T)))
    "this type is defined by nothing but itself:" (define-type T (Id T)))
   (((define-type (T A) (U A (T (Listof A)))))
    "this type is defined by nothing but itself:" (define-type (T A) (U A (T (Listof A)))))
   (((define-type (T A) (U A (T (Pairof A A)))))
    "this type is defined by nothing but itself:" (define-type (T A) (U A (T (Pairof A A)))))
   ;; Say no to yourself, and be right about everything else.  Are you a P?  Then your no is wrong,
   ;; and you are none.  Are you none?  Then your no is right, and you are one.
   (((define-type P (-> Any Boolean : P)))
    "this type stands in a test of its own:" (define-type P (-> Any Boolean : P)))
   (((define-type P (-> Any Boolean : Integer / (Listof P))))
    "this type stands in a test of its own:"
    (define-type P (-> Any Boolean : Integer / (Listof P))))
   (((define-type P (Pairof Q Q)) (define-type Q (U Integer (-> Any Boolean : P))))
    "this type stands in a test of its own:"
    (define-type Q (U Integer (-> Any Boolean : P))))
   (((define-type (Test A) (-> Any Boolean : A)) (define-type P (Test P)))
    "this type stands in a test of its own:" (define-type P (Test P)))
   (((define-type (Test A) (-> Any Boolean : A)) (define-type (Both A) (List (Test A) (Test A)))
     (define-type P (U Integer (Both (Chain P)))))
    "this type stands in a test of its own:" (define-type P (U Integer (Both (Chain P)))))
   (((define-type (T A) (U '() (Pairof (-> Any Boolean : A) (T (T A))))))
    "this type stands in a test of its own:"
    (define-type (T A) (U '() (Pairof (-> Any Boolean : A) (T (T A))))))))

;; These look like some of those, and there is nothing wrong with them.
(for-each
 (lambda (ds) (test-equal (text ds) #f (refused (define-types ds names))))
 '(((define-type (Id A) A) (define-type T (Id (Id Integer))))
   ((define-type (Id A) A) (define-type T (U '() (Pairof (Id T) '()))))
   ((define-type (T A) (U '() (Pairof A (T (Listof A))))))      ; it goes on for ever
   ((define-type (T A) (U '() (Pairof A (T (Pairof A A))))))
   ((define-type P (-> P Boolean : Integer)))
   ((define-type (Test A) (-> Any Boolean : A))
    (define-type P (U '() (Pairof (Test Integer) (Chain P)))))
   ((define-type (Checked A B) (Pairof B (-> Any Boolean : A)))
    (define-type P (U '() (Checked Integer P))))
   ((define-type (T A) (U '() (Pairof (-> Any Boolean : A) (T (Listof A))))))
   ((define-type Integer String))))     ; a name can be taken again, and then means this

;; ---- What cannot be written on a page

(define (circle)                        ; #0=(U Integer #0#)
  (let ((l (list 'U 'Integer 'Integer))) (set-car! (cddr l) l) l))
(define (ring)                          ; #0=(U Integer . #0#)
  (let ((l (list 'U 'Integer))) (set-cdr! (cdr l) l) l))
(define a-circle "this is a circle, or much too large:")
(for-each
 (lambda (t)
   (test-equal "a circle" a-circle (car (refused (parse t names))))
   (test-equal "in a definition" a-circle
     (car (refused (define-types (list (list 'define-type 'T t)) names)))))
 (list (circle) (ring)))
(test-equal "a circle of definitions" "I want a list of definitions:"
  (car (refused (define-types (let ((l (list '(define-type T Integer)))) (set-cdr! l l) l) names))))

(test-end)
