;; Numbers written in one piece, records and their fields, types with one element, and
;; features that a type claims: what the kernel says to a single question.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof records")
(set-step-limit! 20000)

(define mismatch "(kernel) type mismatch:")
(define no-field "(kernel) no such field")
(define no-feature "(kernel) the type may not have this feature")
(define no-numbers "(kernel) numbers need the standard natural numbers")
(define too-large "(kernel) constructor field is in too large a universe")

(define-syntax outcome
  (syntax-rules () ((_ e) (guard (x ((error-object? x) (error-object-message x))) e))))
(define (declare! env . ds)
  (outcome (begin (for-each (lambda (d) (run-core env d)) ds) 'accepted)))
(define (environment . ds)
  (let ((env (make-environment))) (for-each (lambda (d) (run-core env d)) ds) env))
(define nat '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat))))
(define logic
  '((inductive False () 0 Prop) (inductive True () 0 Prop (True.intro True))
    (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop)) (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))))

(define env
  (apply environment nat
    `(,@logic
      (inductive point () 0 Type (point.at (-> Nat Nat point)))
      (inductive both () 2 (-> Prop Prop Prop) (both.mk (forall ((p Prop) (q Prop)) (-> p q (both p q)))))
      (inductive duo () 2 (-> Type Type Type) (duo.mk (forall ((A Type) (B Type)) (-> A B (duo A B)))))
      (inductive dep () 1 (-> (-> Nat Type) Type) (dep.mk (forall ((F (-> Nat Type)) (i Nat)) (-> (F i) (dep F)))))
      (inductive fun1 () 0 Type (fun1.mk (-> (-> Nat Nat) fun1)))
      (inductive unit () 0 Type (unit.mk unit)) (inductive unit2 () 0 Type (unit2.mk unit2))
      (inductive tagged () 1 (-> Nat Type) (tagged.mk (forall ((n Nat)) (tagged n))))
      (inductive chain () 0 Type (chain.end chain) (chain.next (-> chain chain)))
      (inductive self () 0 Type (self.mk (-> Nat self self)))
      (inductive at () 0 (-> Nat Type) (at.mk (-> Nat (at 0))))
      (inductive nest () 0 Type (nest.mk (-> nest nest))) (axiom bean-galey () nest)
      (axiom P () Prop) (axiom h () P) (axiom k () P) (axiom told () (-> P P Nat))
      (axiom p () point) (axiom q () point) (axiom f () (-> Nat point)) (axiom n () Nat)
      (axiom u () unit) (axiom v () unit) (axiom u2 () unit2) (axiom fu () (-> Nat unit)) (axiom pu () (-> Prop unit)) (axiom pv () (-> False unit)) (axiom gu () (-> Nat unit))
      (axiom F () (-> Nat Type)) (axiom d () (dep F)) (axiom s () self) (axiom a () (at 0)) (axiom c () chain)
      (axiom g () fun1) (axiom hh () (both P P)) (axiom t0 () (tagged 0)) (axiom t1 () (tagged 1))
      (axiom dd () (duo Nat unit)) (axiom ee () (duo Nat unit)) (axiom uu () (duo unit (tagged 3))) (axiom ww () (duo unit (tagged 3)))
      (def two () Nat 2) (def there () point (point.at 3 4)) (def Pair () (-> Type Type) (fun ((A Type)) (duo A A)))
      (axiom pr () (Pair Nat)) (axiom w () (-> point Nat)) (axiom tuwetali () point)
      (inductive evid () 1 (-> Prop Type) (evid.mk (forall ((p Prop)) (-> p (evid p))))) (axiom e1 () (evid P)) (axiom e2 () (evid P)))))

(define (type-of x) (outcome (term->core (infer env (core->term x)))))
(define (value x) (outcome (term->core (whnf env (core->term x)))))
(define (written x) (term->core (core->term x)))        ; 2 is (Nat.succ (Nat.succ Nat.zero))
(define (equal-both-ways? a b)
  (let ((a (core->term a)) (b (core->term b)))
    (let ((one (outcome (def-eq? env a b))) (other (outcome (def-eq? env b a))))
      (if (equal? one other) one (list one other)))))

;;;; Numbers

(test-equal "a number has the type Nat" 'Nat (type-of '(lit 7)))
(test-equal "a number stays in one piece" '(lit 7) (value '(lit 7)))
(test-equal "a number and what its constructors make" '(#t #t #t #t #f #f #f #f #f)
  (map (lambda (x) (equal-both-ways? '(lit 2) x))
       '((lit 2) 2 (Nat.succ (lit 1)) two (lit 1) 1 3 n (Nat.succ n))))
(test-equal "zero" '(#t #t #f #f) (map (lambda (x) (equal-both-ways? '(lit 0) x)) '((lit 0) Nat.zero (lit 1) (Nat.succ n))))
(test-equal "a number is taken apart" '((lit 4) Nat.zero (Nat.succ n))
  (map value '(((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((x Nat) (ih Nat)) x) (lit 5))
               ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((x Nat) (ih Nat)) x) (lit 0))
               ((@ Nat.rec 1) (fun ((x Nat)) Nat) (Nat.succ n) (fun ((x Nat) (ih Nat)) ih) (lit 9)))))
(test-equal "to compare large numbers takes no steps" '(#t #f)
  (map (lambda (x) (equal-both-ways? '(lit 1000000000000000000000) x))
       '((lit 1000000000000000000000) (lit 1000000000000000000001))))
(test-equal "what is no number" '("(kernel) not a natural number" "(kernel) not a natural number" "(kernel) not a natural number")
  (map (lambda (n) (outcome (mk-lit n))) '(-1 1/2 x)))

;; Each of these has something else under the name of Nat.
(define (number-in . ds) (outcome (begin (infer (apply environment ds) (core->term '(lit 0))) 'accepted)))
(test-equal "numbers are only for the usual Nat" (cons 'accepted (vector->list (make-vector 9 no-numbers)))
  (list (number-in nat)
        (number-in)
        (number-in '(axiom Nat () Type))
        (number-in '(inductive Nat () 0 Type (Nat.zero Nat)))
        (number-in '(inductive Nat () 0 Type (Nat.succ (-> Nat Nat)) (Nat.zero Nat)))
        (number-in '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)) (Nat.more Nat)))
        (number-in '(inductive Nat () 0 (Type 1) (Nat.zero Nat) (Nat.succ (-> Nat Nat))))
        (number-in '(inductive Nat () 0 Type (Nat.zero (-> Prop Nat)) (Nat.succ (-> Nat Nat))))
        (number-in '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat Nat))))
        (number-in '(inductive other () 0 Type (Nat other)))))
(test-equal "nor for one with levels" #f                      ; the second kernel has another reason
  (eq? 'accepted (number-in '(inductive Nat (u) 0 Type (Nat.zero (@ Nat u)) (Nat.succ (-> (@ Nat u) (@ Nat u)))))))
(test-equal "Nat may be written in other words" 'accepted
  (number-in '(def Small () (Type 1) Type) '(inductive Nat () 0 Small (Nat.zero Nat) (Nat.succ (forall ((n Nat)) Nat)))))
(test-equal "a type cannot hide itself in a number" no-numbers
  (declare! (environment) '(inductive Nat () 1 (-> Type Type) (Nat.mk (forall ((A Type)) (-> (let ((x A (lit 0))) A) (Nat A)))))))

;;;; Fields

(test-equal "the type of a field" '(Nat P (F (proj dep 0 d)) (-> Nat Nat) unit Nat)
  (map type-of '((proj point 1 p) (proj both 0 hh) (proj dep 1 d) (proj fun1 0 g) (proj duo 1 dd) (proj duo 1 pr))))
(test-equal "no such field" (vector->list (make-vector 9 no-field))
  (map type-of '((proj point 2 p) (proj duo 0 p) (proj Nat 0 n) (proj at 0 a) (proj chain 0 c)
                 (proj point 0 Nat) (proj unit 0 u) (proj nothing 0 p) (proj point 0 point.at))))
(test-equal "what the field is taken out of is checked" '("(kernel) type mismatch:" "(kernel) unknown constant")
  (map type-of '((proj point 0 (point.at 1 Nat.succ)) (proj point 0 nobody))))
(test-equal "a field of a type that contains itself" '(Nat self) (map type-of '((proj self 0 s) (proj self 1 s))))
(test-equal "what a field computes to" (map written '(3 (lit 4) n (proj point 0 p) (proj point 0 (f 1)) (Nat.succ n) 3))
  (map value '((proj point 0 (point.at 3 4)) (proj point 1 (point.at 3 (lit 4))) (proj duo 0 (duo.mk Nat unit n u))
               (proj point 0 p) (proj point 0 (f 1)) ((proj fun1 0 (fun1.mk Nat.succ)) n) (proj point 0 there))))
(test-equal "a field that is a function, with an argument" #t
  (equal-both-ways? '((proj fun1 0 (fun1.mk (fun ((x Nat)) (Nat.succ x)))) 4) 5))
(test-equal "fields of two things" '(#t #f #f #f #t #t)
  (map equal-both-ways?
       '((proj point 0 p) (proj point 0 p) (proj point 0 p) ((proj fun1 0 g) 1) ((proj fun1 0 g) 1) (proj both 0 hh))
       '((proj point 0 p) (proj point 1 p) (proj point 0 q) ((proj fun1 0 g) 2) ((proj fun1 0 g) (lit 1)) k)))
;; This name was chosen for its hash: with it, fields 0 and 1 have the same one.
(test-equal "two fields with the same hash" #f (equal-both-ways? '(proj point 0 tuwetali) '(proj point 1 tuwetali)))
;; And with this one, field 0 has the hash of the whole, and so has field 0 of that.
(test-equal "a field and its own field, with the same hash" '(#f #f)
  (let* ((a (mk-proj 'nest 0 (core->term 'bean-galey))) (b (mk-proj 'nest 0 a)))
    (list (def-eq? env a b) (def-eq? env b a))))
;; Not a question that the kernel asks itself, since one of the two has no type.
(test-equal "the same field, said to be of two types" '(#f #f)
  (map (lambda (a b) (eq? #t (outcome (def-eq? env (core->term a) (core->term b)))))
       '((proj point 0 p) (proj both 0 p)) '((proj both 0 p) (proj point 0 p))))
(test-equal "which field must be a number, and the type a name"
  '("(kernel) not a natural number" "(kernel) a name must be a symbol")
  (list (outcome (mk-proj 'point -1 (core->term 'p))) (outcome (mk-proj "point" 0 (core->term 'p)))))
(test-equal "a variable inside of what a field is taken out of" '("(kernel) loose bound variable" "(kernel) free variable")
  (list (outcome (infer env (mk-proj 'point 0 (mk-bvar 0))))
        (outcome (add-definition! env 'open '() (core->term 'Nat) (mk-proj 'point 0 (fresh-fvar 'x (core->term 'point)))))))

;;;; Records

(test-equal "a record is the record of its fields" '(#t #t #f #f #t #t)
  (map equal-both-ways? '(p (f 1) p p dd d)
       '((point.at (proj point 0 p) (proj point 1 p)) (point.at (proj point 0 (f 1)) (proj point 1 (f 1)))
         (point.at (proj point 1 p) (proj point 0 p)) (point.at (proj point 0 q) (proj point 1 p))
         (duo.mk Nat unit (proj duo 0 dd) u) (dep.mk F (proj dep 0 d) (proj dep 1 d)))))
(test-equal "two that are written as records" '(#t #f #f)
  (map equal-both-ways? '((point.at 1 2) (point.at 1 2) (point.at 1 2)) '((point.at (lit 1) two) (point.at 2 1) (point.at 1 n))))
(test-equal "a recursor takes any record apart" (map written '((proj point 1 p) 4 (proj point 0 (f 2))))
  (map (lambda (r x) (value `((@ point.rec 1) (fun ((x point)) Nat) (fun ((a Nat) (b Nat)) ,r) ,x))) '(b b a) '(p there (f 2))))
(test-equal "also a proof, which is not computed" '((proj both 1 hh) Nat.zero)
  (map value '(((@ both.rec 0) P P (fun ((x (both P P))) P) (fun ((x P) (y P)) y) hh)
               ((@ both.rec 1) P P (fun ((x (both P P))) Nat) (fun ((x P) (y P)) Nat.zero) hh))))
;; What is taken apart stands in the answer: computed if it is data, and as it was written if it is a proof.
(define (first-and-second pair)
  `((@ both.rec 1) P P (fun ((x (both P P))) Nat) (fun ((x P) (y P)) (told x y)) ,pair))
(test-equal "what the fields are taken out of" (map written '((proj point 1 p) (told (proj both 0 ((fun ((x (both P P))) x) hh)) (proj both 1 ((fun ((x (both P P))) x) hh)))))
  (map value `(((@ point.rec 1) (fun ((x point)) Nat) (fun ((a Nat) (b Nat)) b) ((fun ((x point)) x) p))
               ,(first-and-second '((fun ((x (both P P))) x) hh)))))
(test-equal "a pair of proofs that is written as one, also in another place" '((told h k) (told h k) (told h k) (told h k))
  (map value `(,(first-and-second '(both.mk P P h k))
               ((fun ((b (both P P))) ,(first-and-second 'b)) (both.mk P P h k))
               ((fun ((b (-> P (both P P)))) ,(first-and-second '(b k))) (both.mk P P h))
               ((fun ((a P) (b (-> P P (both P P)))) ,(first-and-second '(b a k))) h (both.mk P P)))))
(test-equal "but nothing that contains itself, and nothing with an index" '(#f #f #f)
  (list (equal-both-ways? 's '(self.mk (proj self 0 s) (proj self 1 s)))
        (equal-both-ways? 'a '(at.mk (lit 0)))
        (equal-both-ways? 'n '(Nat.succ n))))
(test-equal "no recursor on what contains itself runs without a constructor"
  '((@ self.rec 1) (fun ((x self)) Nat) (fun ((x Nat) (y self) (ih Nat)) ih) s)
  (value '((@ self.rec 1) (fun ((x self)) Nat) (fun ((x Nat) (y self) (ih Nat)) ih) s)))
;; With an argument the recursor takes it apart, whatever it is.
(define (waiting body) `((@ point.rec 1) (fun ((x point)) Nat) (fun ((a Nat) (b Nat)) ,body)))
(test-equal "a recursor that waits for its last argument" '(#t #f #f)
  (map equal-both-ways? (map waiting '((w (point.at a b)) (w (point.at b a)) a)) `(w w ,(waiting 'b))))
;; Nobody should ask this, but who does gets no yes: the types differ, and only they.
(test-equal "things of two types are not equal" '(#f #f #f #f #f #f #f #f #f #f)
  (map equal-both-ways? '((point.at 1 2) (point.at 1 2) (point.at 1 2) u unit.mk t0 fu ((@ Eq.rec 1 1) Nat 0 (fun ((x Nat) (e ((@ Eq 1) Nat 0 x))) Nat) 5 0) pu pv)
       '(Nat.succ Type (unit.mk) u2 u2 t1 (fun ((x Nat)) u2) ((@ Eq.rec 1 1) Nat 1 (fun ((x Nat) (e ((@ Eq 1) Nat 1 x))) Nat) 5 1)
         ((@ unit.rec 1) (fun ((x unit)) unit) unit.mk) ((@ unit.rec 1) (fun ((x unit)) unit) unit.mk))))

;;;; Types with one element

(test-equal "two values of a type with one element" '(#t #t #t #t #t #f #f)
  (map equal-both-ways? '(u fu uu u e1 dd p) '(v gu ww unit.mk e2 ee q)))
(test-equal "whether a type has more than one is seen in all its fields" #f
  (let ((env (environment nat '(inductive unit () 0 Type (unit.mk unit)) '(inductive late () 0 Type (late.mk (-> unit unit Nat late)))
                          '(axiom a () late) '(axiom b () late))))
    (def-eq? env (core->term 'a) (core->term 'b))))

;; What each of these holds is not to be seen at once: a type under another name, one that depends on
;; the field before or on the argument of the function, and one that computes only for a record.
(define hiding
  (apply environment nat
    `(,@logic
      (inductive unit () 0 Type (unit.mk unit)) (def U () Type unit)
      (inductive evid () 1 (-> Prop Type) (evid.mk (forall ((p Prop)) (-> p (evid p)))))
      (def pick () (-> unit Type) (fun ((a unit)) ((@ unit.rec 2) (fun ((x unit)) Type) unit a)))
      (inductive alias () 0 Type (alias.mk (-> U alias)))
      (inductive later () 0 Type (later.mk (forall ((a unit) (b (pick a))) later)))
      (inductive units () 0 Type (units.mk (-> (-> Nat unit) units)))
      (inductive numbers () 0 Type (numbers.mk (-> (-> Nat Nat) numbers)))
      (inductive of-any () 0 (Type 1) (of-any.mk (-> (forall ((A Type)) A) of-any))))))
(test-equal "types with one element that hide it, and two with more" '(#t #t #t #t #t #t #f #f)
  (map (lambda (type)
         (let ((x (fresh-fvar 'x (core->term type))) (y (fresh-fvar 'y (core->term type))))
           (outcome (def-eq? hiding x y))))
       '((-> Nat U) (forall ((n Nat)) (evid ((@ Eq 1) Nat n n))) (forall ((p Prop)) (evid p)) alias later units numbers of-any)))

;; A recursor that waits for the number n stands in front: of a type, of a record, of an element.
(define waiting-for-n
  (environment nat
    '(inductive unit () 0 Type (unit.mk unit)) '(inductive point () 0 Type (point.at (-> Nat Nat point)))
    '(axiom n () Nat) '(axiom p () point) '(axiom q () point) '(axiom u () unit)
    '(def T () Type ((@ Nat.rec 2) (fun ((x Nat)) Type) unit (fun ((k Nat) (r Type)) unit) n)) '(axiom x () T) '(axiom y () T)
    '(def r () point ((@ Nat.rec 1) (fun ((x Nat)) point) p (fun ((k Nat) (r point)) q) n))
    '(def u1 () unit ((@ Nat.rec 1) (fun ((x Nat)) unit) unit.mk (fun ((k Nat) (r unit)) r) n))
    '(def u2 () unit ((@ Nat.rec 1) (fun ((x Nat)) unit) u (fun ((k Nat) (r unit)) unit.mk) n))))
(define (equal-while-waiting? a b)
  (outcome (def-eq? waiting-for-n (core->term a) (core->term b))))
(test-equal "a type that is not known yet is no record" (list #f no-field)
  (list (equal-while-waiting? 'x 'y) (outcome (infer waiting-for-n (core->term '(proj unit 0 x))))))
(test-equal "a record that is not known yet has its fields all the same" '((proj point 1 r) #t #t)
  (list (outcome (term->core (whnf waiting-for-n (core->term '(proj point 1 r)))))
        (equal-while-waiting? '((@ point.rec 1) (fun ((x point)) Nat) (fun ((a Nat) (b Nat)) b) r) '(proj point 1 r))
        (equal-while-waiting? 'r '(point.at (proj point 0 r) (proj point 1 r)))))
(test-equal "and two elements that are not known yet may be the same" #t (equal-while-waiting? 'u1 'u2))

;;;; Claims

(define (claim features type . context)
  (let ((env (apply environment (cons nat context))))
    (outcome (let ((ds (begin (run-core env `(claims ,features ,type)) (environment-declarations env))))
               (inductive-features (declaration-data (environment-ref env (cadr type))))))))
(define (features-of type)
  (let ((env (environment nat type))) (inductive-features (declaration-data (environment-ref env (cadr type))))))
(define pt '(inductive pt () 0 Type (pt.mk (-> Nat pt))))
(define one '(inductive one () 0 Prop (one.mk one)))
(define coin '(inductive coin () 0 Prop (heads coin) (tails coin)))
(define some '(inductive some () 0 Prop (some.mk (-> Nat some))))
(define loop '(inductive loop () 0 Prop (loop.mk (-> loop loop))))
(define ix '(inductive ix () 0 (-> Nat Type) (ix.mk (ix 0))))
(define none '(inductive none () 0 Prop))
(define early '(inductive early () 0 Type (early.mk (-> early Nat early))))
(define late '(inductive late () 0 Prop (late.mk (-> Nat late late))))
(test-equal "a type without claims gets all that is right"
  '((large-elimination eta projections) (large-elimination eta projections K) () (impredicative) (projections)
    (large-elimination) (large-elimination) (impredicative) (large-elimination projections))
  (map features-of (list pt one coin some loop ix none late early)))
(test-equal "a type may claim less" '(() (projections) (large-elimination) (large-elimination K) () (impredicative))
  (map claim '(() (projections) (large-elimination) (large-elimination K) () (impredicative)) (list pt pt pt one none one)))
(test-equal "but no more" (vector->list (make-vector 16 no-feature))
  (map claim '((K) (impredicative) (large-elimination) (K) (projections) (impredicative projections) (impredicative large-elimination)
               (eta projections) (large-elimination) (projections) (eta) (large-elimination) (beauty) (large-elimination impredicative)
               (large-elimination impredicative) (large-elimination K impredicative))
       (list pt pt coin coin coin some some loop loop ix pt one pt one none one)))
(test-equal "what else is noted: is the type in its own fields, and how many are there for eta" '((#t #f) (#f 2) (#f 0) (#t #f))
  (map (lambda (name)
         (let ((i (declaration-data (environment-ref env name))))
           (list (inductive-recursive? i) (recursor-eta (declaration-data (environment-ref env (inductive-recursor i)))))))
       '(Nat point unit chain)))
(test-equal "whether anything was claimed is noted" '(#f #t #t)
  (map (lambda (d) (inductive-claimed? (declaration-data (environment-ref (environment nat d) 'pt))))
       (list pt `(claims () ,pt) `(claims (projections) ,pt))))
(test-equal "a field that is too large must be claimed" (list too-large too-large) (map claim '(() ()) (list some late)))
(define-syntax with-claims
  (syntax-rules ()
    ((_ features type question ...)
     (let ((env (environment nat '(claims features type) '(axiom x () one) '(axiom y () one))))
       (list (outcome (term->core (infer-or-value env 'question))) ...)))))
(define (infer-or-value env q)
  (let ((t (core->term (cadr q)))) (if (eq? (car q) 'type) (infer env t) (whnf env t))))
(define-syntax asked
  (syntax-rules () ((_ features) (with-claims features (inductive one () 0 Type (one.mk (-> Nat one)))
    (type (proj one 0 x)) (value ((@ one.rec 1) (fun ((x one)) Nat) (fun ((n Nat)) (lit 5)) x))))))
(test-equal "what is not claimed is not there"
  `((Nat (lit 5)) (Nat ((@ one.rec 1) (fun ((x one)) Nat) (fun ((n Nat)) (lit 5)) x))
    (,no-field ((@ one.rec 1) (fun ((x one)) Nat) (fun ((n Nat)) (lit 5)) x)))
  (list (asked (eta projections large-elimination)) (asked (projections large-elimination)) (asked (large-elimination))))
(test-equal "two values of a type that does not claim it" '(#t #f)
  (map (lambda (features)
         (let ((env (environment `(claims ,features (inductive one () 0 Type (one.mk one))) '(axiom x () one) '(axiom y () one))))
           (def-eq? env (core->term 'x) (core->term 'y))))
       '((eta projections) (projections))))
(test-equal "a recursor that is not claimed makes no data" '(1 0)
  (map (lambda (features)
         (let ((env (environment nat `(claims ,features ,pt))))
           (length (declaration-params (environment-ref env 'pt.rec)))))
       '((large-elimination) ())))
(test-equal "K computes, and so does a record without fields" '((lit 5) (lit 5))
  (map (lambda (features)
         (let ((env (environment nat `(claims ,features ,one) '(axiom x () one))))
           (outcome (term->core (whnf env (core->term '((@ one.rec 1) (fun ((x one)) Nat) (lit 5) x)))))))
       '((K large-elimination) (eta projections large-elimination))))
(test-equal "the list of claims stays what it was" '(projections)
  (let ((env (environment nat)) (claims (list 'projections)))
    (add-inductive! env 'pt '() 0 (core->term 'Type) (list (cons 'pt.mk (core->term '(-> Nat pt)))) claims)
    (set-car! claims 'eta)
    (set-car! (inductive-features (declaration-data (environment-ref env 'pt))) 'eta)
    (inductive-features (declaration-data (environment-ref env 'pt)))))
(test-equal "claims are a list with an end" "(kernel) not a list"
  (let ((claims (list 'projections 'eta)))
    (set-cdr! (cdr claims) claims)
    (outcome (add-inductive! (environment nat) 'pt '() 0 (core->term 'Type) '() claims))))
(test-equal "while a type is checked nothing is known about it" no-field
  (declare! (environment nat)
            '(inductive T () 0 Type (T.mk (forall ((x T)) (-> ((fun ((y Nat)) Nat) (proj T 0 x)) T))))))

;; What is inside of a record counts: this field is a function from T, and that one has T at another parameter.
(define holder '(inductive holder () 0 (Type 2) (holder.mk (-> (Type 1) holder))))
(test-equal "a type inside of a projection"
  '("(kernel) the type occurs to the left of an arrow" "(kernel) the type occurs at parameters other than its own" (large-elimination))
  (list (declare! (environment nat holder)
                  '(inductive T () 0 (Type 1) (T.mk (-> (-> (proj holder 0 (holder.mk T)) Nat) T))))
        (declare! (environment nat holder)
                  '(inductive T () 1 (-> Type (Type 1)) (T.mk (forall ((A Type)) (-> (proj holder 0 (holder.mk (T Nat))) (T A))))))
        (let ((env (environment nat holder '(inductive T () 0 (Type 1) (T.end T) (T.mk (-> (proj holder 0 (holder.mk T)) T))))))
          (inductive-features (declaration-data (environment-ref env 'T))))))

;; A type that is a field itself.  Whatever has this type is not a holder, though `holder` stands in the type.
(let ((env (environment nat holder '(axiom H () holder) '(axiom y () (proj holder 0 H)))))
  (test-equal "a value whose type is a field" no-field (outcome (infer env (core->term '(proj holder 0 y)))))
  (test-equal "a type, and the field of such a record" '(#f #f)
    (let ((a (core->term 'holder)) (b (core->term '(proj holder 0 H)))) (list (def-eq? env a b) (def-eq? env b a))))
  (test-equal "so neither is taken for the other" (list mismatch mismatch)
    (map (lambda (t) (outcome (infer env (core->term t)))) '(((fun ((x (proj holder 0 H))) x) H) ((fun ((x holder)) x) y))))
  (test-equal "and a type with such a value in it" '(accepted (large-elimination eta projections))
    (let ((answer (declare! env '(inductive T () 0 (Type 1) (T.mk (-> (proj holder 0 H) T))))))
      (list answer (inductive-features (declaration-data (environment-ref env 'T)))))))

;;;; Constants that never unfold

(define hidden (environment nat '(opaque seven () Nat 7) '(def eight () Nat (lit 8))))
(test-equal "nobody sees the value of an opaque constant" '(seven (lit 8) #f #t)
  (append (map (lambda (x) (term->core (whnf hidden (core->term x)))) '(seven eight))
          (map (lambda (x) (def-eq? hidden (core->term 'seven) (core->term x))) '(7 seven))))
(test-equal "but the kernel has checked it, and all the rest"
  (list mismatch "(kernel) already declared" "(kernel) not a type" "(kernel) universe parameter given twice" "(kernel) undeclared universe parameter")
  (map (lambda (d) (declare! hidden d))
       '((opaque wrong () Nat Nat) (opaque seven () Nat 7) (opaque wrong () 7 7) (opaque wrong (u u) Nat 7) (opaque wrong () Nat (let ((x (Sort (succ u)) (Sort u))) 7)))))

;;;; What a theorem rests on

(test-equal "axioms behind a number, and behind and in a projection" '(() (P) (P h))
  (let ((env (environment nat '(axiom P () Prop) '(axiom h () P) '(inductive box () 0 Type (box.mk (-> P box)))
                          '(def a () Nat (lit 3)) '(def b () (-> box P) (fun ((x box)) (proj box 0 x)))
                          '(def c () P (proj box 0 (box.mk h))))))
    (map (lambda (n) (axioms-used env n)) '(a b c))))

(test-end)
