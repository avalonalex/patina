;; The door of `(patina proof)`'s kernel: what other libraries hand over and get back.
;;
;; That are pairs, which anybody can change, values that are no terms at all, and
;; terms that ask for more work than there is time.  Each of the first few tests is
;; an attempt to prove `False` by changing a list after the kernel has looked at it.
;; They work on a kernel that keeps such a list or gives its own away.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof door")

(define (declare! env . ds) (for-each (lambda (d) (run-core env d)) ds))
(define-syntax outcome
  (syntax-rules ()
    ((_ body ...)
     (guard (e ((error-object? e) (error-object-message e))) body ... 'accepted))))

(define (start)
  (let ((env (make-environment)))
    (declare! env
      '(inductive True () 0 Prop (True.intro True))
      '(inductive False () 0 Prop)
      '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
      '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
         (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
      '(axiom Pair () (-> Nat Nat Nat))
      '(def is-zero () (-> Nat Prop)
         (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Prop) True (fun ((k Nat) (ih Prop)) False) n)))
      '(theorem zero-ne-one () (-> ((@ Eq 1) Nat 0 1) False)
         (fun ((h ((@ Eq 1) Nat 0 1)))
           ((@ Eq.rec 0 1) Nat 0 (fun ((x Nat) (e ((@ Eq 1) Nat 0 x))) (is-zero x)) True.intro 1 h)))
      ;; At level 0 this is true, since any two proofs are equal.  At level 1 it is false.
      '(def AllEqual (u) Prop (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b))))
    env))

;; ---------------------------------------------------------------------------
;; Lists that are changed afterwards
;; ---------------------------------------------------------------------------

;; Prove AllEqual at level 0, turn the 0 into a 1, and use it on 0 and 1.
(define proof '(fun ((A Prop) (a A) (b A)) ((@ Eq.refl 0) A a)))
(define boom '(theorem boom () False (zero-ne-one (all-equal Nat 0 1))))
(define level-one (level-succ level-zero))
(define mismatch "(kernel) type mismatch:")

(test-equal "nothing changed" mismatch
  (let ((env (start)))
    (declare! env `(theorem all-equal () (@ AllEqual 0) ,proof))
    (outcome (declare! env boom))))
(test-equal "the levels given to mk-const" mismatch
  (let ((env (start)) (levels (list level-zero)))
    (add-theorem! env 'all-equal '() (mk-const 'AllEqual levels) (core->term proof))
    (set-car! levels level-one)
    (outcome (declare! env boom))))
(test-equal "the levels const-levels answers" mismatch
  (let ((env (start)))
    (declare! env `(theorem all-equal () (@ AllEqual 0) ,proof))
    (set-car! (const-levels (declaration-type (environment-ref env 'all-equal))) level-one)
    (outcome (declare! env boom))))

;; First u v is AllEqual u.  With the parameters exchanged, First 0 1 is AllEqual 1.
(test-equal "the parameters given to add-definition!" mismatch
  (let ((env (start)) (params (list 'u 'v)))
    (add-definition! env 'First params (core->term 'Prop) (core->term '(@ AllEqual u)))
    (declare! env `(theorem all-equal () (@ First 0 1) ,proof))
    (set-car! params 'v) (set-car! (cdr params) 'u)
    (outcome (declare! env boom))))
(test-equal "the parameters declaration-params answers" mismatch
  (let ((env (start)))
    (declare! env (list 'def 'First (list 'u 'v) 'Prop '(@ AllEqual u))
              `(theorem all-equal () (@ First 0 1) ,proof))
    (let ((params (declaration-params (environment-ref env 'First))))
      (set-car! params 'v) (set-car! (cdr params) 'u))
    (outcome (declare! env boom))))

;; The rule for 1 + n says what (is-zero 1) is.
(test-equal "the rules recursor-rules answers" mismatch
  (let ((env (start)))
    (declare! env '(theorem one-not-zero () (-> (is-zero 1) False) (fun ((h (is-zero 1))) h)))
    (set-cdr! (assq 'Nat.succ (recursor-rules (declaration-data (environment-ref env 'Nat.rec))))
              (core->term '(fun ((m (-> Nat (Sort u))) (z (m 0))
                                 (s (forall ((n Nat)) (-> (m n) (m (Nat.succ n))))) (n Nat)) z)))
    (outcome (declare! env '(theorem boom () False (one-not-zero True.intro))))))

;; With these nothing false could be proved: what the kernel would say of `a`
;; afterwards is a case of what it said before.  They are copied all the same.
(test-equal "the parameters given to add-axiom!" '(u v)
  (let ((env (start)) (params (list 'u 'v)))
    (add-axiom! env 'a params (core->term '(Sort (max u v))))
    (set-car! params 'w)
    (declaration-params (environment-ref env 'a))))
(test-equal "the parameters given to add-opaque!" '(u v)
  (let ((env (start)) (params (list 'u 'v)))
    (add-opaque! env 'a params (core->term 'True) (core->term 'True.intro))
    (set-car! params 'w)
    (declaration-params (environment-ref env 'a))))
(test-equal "the parameters given to add-theorem!" '(u v)
  (let ((env (start)) (params (list 'u 'v)))
    (add-theorem! env 'a params (core->term 'True) (core->term 'True.intro))
    (set-car! params 'w)
    (declaration-params (environment-ref env 'a))))
(test-equal "the parameters given to add-inductive!" '(u v)
  (let ((env (start)) (params (list 'u 'v)))
    (add-inductive! env 'a params 0 (core->term '(Sort (succ (max u v)))) '())
    (set-car! params 'w)
    (declaration-params (environment-ref env 'a))))
;; add-quotient! (#1223) looks at this list: it must be the one of the declaration.
(test-equal "the constructors inductive-constructors answers" '(Nat.zero Nat.succ)
  (let* ((env (start)) (info (declaration-data (environment-ref env 'Nat))))
    (set-cdr! (inductive-constructors info) '())
    (inductive-constructors info)))
(test-equal "the list environment-declarations answers" 'True
  (let ((env (start)))
    (set-car! (environment-declarations env) 'nothing)
    (declaration-name (car (environment-declarations env)))))

;; ---------------------------------------------------------------------------
;; What is no term, level or name
;; ---------------------------------------------------------------------------

;; Where the reason is #t, the words are those of the Scheme system: there the
;; kernel trips over the value, and nothing is declared.
(define-syntax refused
  (syntax-rules ()
    ((_ what reason (env) expression)
     (test-equal what '(reason #f)
       (let ((env (start)))
         (list (guard (e (#t (or (eq? reason #t) (error-object-message e)))) expression 'accepted)
               (environment-ref env 'a)))))))
(define nat (mk-const 'Nat '()))
(refused "a number for a level" #t (env) (add-axiom! env 'a '() (mk-sort 5)))
(refused "a number inside a level" #t (env)
         (add-axiom! env 'a '(u) (mk-sort (level-max (level-param 'u) 5))))
(refused "a number for a term" #t (env) (add-axiom! env 'a '() (mk-app nat 5)))
(refused "half a variable" #t (env)
         (add-definition! env 'a '() (core->term '(-> Nat Nat Nat))
                          (mk-lam 'x nat (mk-lam 'y nat (mk-bvar 1/2) 'explicit) 'explicit)))
;; Whoever adds 1 to an index that is no exact number gets one that is not above it.
(define (an-index i) (lambda () (add-axiom! (start) 'a '() (mk-pi 'x nat (mk-bvar i) 'explicit))))
(test-equal "what is no index" (make-list 6 "(kernel) not an index")
  (map (lambda (i) (outcome ((an-index i)))) (list -1 1/2 1. 1e30 (expt 10 100) 'x)))
(refused "a string for a name" "(kernel) a name must be a symbol" (env)
         (add-axiom! env "a" '() nat))
(refused "a number for a level parameter"
         "(kernel) universe parameters must be a list of symbols" (env)
         (add-axiom! env 'a '(5) nat))
(refused "a symbol for the level parameters" "(kernel) not a list" (env) (add-axiom! env 'a 'u nat))
(refused "an improper list of level parameters" "(kernel) not a list" (env) (add-axiom! env 'a '(u . v) nat))

;; With a variable called 1, "not every number is 1" was printed as
;; (-> (forall ((1 Nat)) ((@ Eq 1) Nat 1 1)) False), which is false (#1245).  And a list
;; for a name could be changed after the theorem was printed.
(test-equal "a variable's name must be a symbol" '("(kernel) a name must be a symbol" 1)
  (let ((names (list 1 "x" #f '(f x)))
        (makers (list (lambda (x) (mk-pi x nat nat 'explicit)) (lambda (x) (mk-lam x nat nat 'explicit))
                      (lambda (x) (mk-let x nat nat nat)) (lambda (x) (fresh-fvar x nat)))))
    (let loop ((all (apply append (map (lambda (make) (map (lambda (x) (outcome (make x))) names)) makers)))
               (different '()))
      (cond ((null? all) (list (car different) (length different)))
            ((member (car all) different) (loop (cdr all) different))
            (else (loop (cdr all) (cons (car all) different)))))))

;; These went round for ever (#1244).
(define (circle x) (let ((l (list x))) (set-cdr! l l) l))
(define x (fresh-fvar 'x nat))
(define open-term (mk-app nat (mk-bvar 0)))
(define list-takers
  (list (list 'mk-const (lambda (l) (mk-const 'a l)) level-zero)
        (list 'apply-term (lambda (l) (apply-term nat l)) nat)
        (list 'instantiate* (lambda (l) (instantiate* open-term l)) nat)
        (list 'abstract* (lambda (l) (abstract* x l)) x)
        (list 'lam-over (lambda (l) (lam-over l x)) x)
        (list 'pi-over (lambda (l) (pi-over l nat)) x)
        (list 'add-axiom! (lambda (l) (add-axiom! (start) 'a l nat)) 'u)
        (list 'add-definition! (lambda (l) (add-definition! (start) 'a l nat nat)) 'u)
        (list 'add-theorem! (lambda (l) (add-theorem! (start) 'a l nat nat)) 'u)
        (list 'add-opaque! (lambda (l) (add-opaque! (start) 'a l nat nat)) 'u)
        (list 'add-inductive! (lambda (l) (add-inductive! (start) 'a l 0 (mk-sort level-zero) '())) 'u)
        (list 'constructors (lambda (l) (add-inductive! (start) 'a '() 0 (mk-sort level-zero) l)) (cons 'c nat))))
(test-equal "lists that go round in a circle"
  (map (lambda (t) (list (car t) "(kernel) not a list")) list-takers)
  (map (lambda (t) (list (car t) (outcome ((cadr t) (circle (car (cddr t))))))) list-takers))

;; ---------------------------------------------------------------------------
;; Questions that would take hours
;; ---------------------------------------------------------------------------

(define gave-up "(kernel) gave up; steps allowed:")

;; A step is one place in a term or one element of a list.  Each of these has a list of 300,
;; and once counted one step for all of it, or none (#1244).
(define (numbered s i) (string->symbol (string-append s (number->string i))))
(define (many n f) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons (f i) l)))))
(define us (many 300 (lambda (i) (numbered "u" i))))
(define levels (map level-param us))
(define zeros (map (lambda (u) level-zero) us))
(define vars (many 300 (lambda (i) (fresh-fvar 'x nat))))
(define nats (map (lambda (u) nat) us))
(define long (apply-term nat nats))
(define last-var (car (list-tail vars 299)))
(define wide (let ((env (start))) (add-axiom! env 'wide us nat) env))
(define long-questions
  (list (list 'term-head (lambda () (term-head long)))
        (list 'term-args (lambda () (term-args long)))
        (list 'apply-term (lambda () (apply-term nat nats)))
        (list 'instantiate* (lambda () (instantiate* (mk-bvar 299) nats)))
        (list 'abstract* (lambda () (abstract* (car vars) vars)))
        (list 'lam-over (lambda () (lam-over vars nat)))
        (list 'pi-over (lambda () (pi-over vars nat)))
        (list 'level-substitute (lambda () (level-substitute (level-param 'u300) us zeros)))
        (list 'instantiate-level-params (lambda () (instantiate-level-params (mk-sort (level-param 'u300)) us zeros)))
        (list 'circles (lambda () (level-substitute (level-param 'v) (circle 'u) (circle level-zero))))
        (list 'the-levels-of-a-constant (lambda () (infer wide (mk-const 'wide zeros))))
        (list 'add-axiom! (lambda () (add-axiom! (start) 'a us nat)))))
(set-step-limit! 250)
(test-equal "long lists take many steps" (map (lambda (q) (list (car q) gave-up)) long-questions)
  (map (lambda (q) (list (car q) (outcome ((cadr q))))) long-questions))
(set-step-limit! 1000)
(test-equal "but not too many" '(accepted accepted accepted accepted accepted accepted accepted)
  (map (lambda (q) (outcome ((cadr q))))
       (let loop ((i 7) (l long-questions)) (if (= i 0) '() (cons (car l) (loop (- i 1) (cdr l)))))))

;; A walk is as long as the term or the level it goes through.  Each of these is allowed about
;; half the steps it needs, and it is easy to forget a place where they should be counted.
(define (times n f x) (if (= n 0) x (f (times (- n 1) f x))))
(define shared (times 10 (lambda (l) (level-max l (level-succ l))) (level-param 'u)))
(define (tower) (times 100 level-succ (level-max (level-param 'u) (level-max (level-param 'v) (level-param 'w)))))
(define-syntax gives-up
  (syntax-rules ()
    ((_ name limit question)
     (begin (set-step-limit! limit)
            (test-equal name (list gave-up 'accepted)
              (let ((few (outcome question))) (set-step-limit! (* 4 limit)) (list few (outcome question))))))))
(gives-up "a deep term" 150 (instantiate (times 300 (lambda (t) (mk-app nat t)) (mk-bvar 0)) nat))
(gives-up "the parameters of a level" 2100 (add-axiom! (start) 'a '(u) (mk-sort shared)))
(gives-up "filling in a level" 2100 (level-substitute shared '(u) (list level-zero)))
(gives-up "a high level" 6000 (level=? (tower) (level-max level-zero (tower))))
(gives-up "comparing each name with all others" 20000 (add-axiom! (start) 'a us nat))
(set-step-limit! 5000000)
(test-equal "a name given twice, but not at first" "(kernel) universe parameter given twice"
  (outcome (add-axiom! (start) 'a '(w u u) nat)))

;; Each line uses the one before it twice, so with all of them filled in this is a tree with
;; 2^60 leaves.  Nobody fills them in to see that the last one is a number.  But a type that
;; speaks about the last one is answered without the lines, and there they are filled in.
(define (doubling end)
  `(fun ((x Nat))
     ,(let loop ((i 0) (x 'x))
        (if (= i 60)
            (end x)
            (let ((y (numbered "x" i)))
              `(let ((,y Nat (Pair ,x ,x))) ,(loop (+ i 1) y)))))))
(define big `(def big () (forall ((x Nat)) ((@ Eq 1) Nat x x)) ,(doubling (lambda (x) `((@ Eq.refl 1) Nat ,x)))))
(set-step-limit! 20000)
(test-equal "a term that doubles 60 times" 'accepted
  (outcome (declare! (start) `(def small () (-> Nat Nat) ,(doubling (lambda (x) x))))))
(test-equal "a type that doubles 60 times" (list gave-up #f)
  (let ((env (start)))
    (list (outcome (declare! env big)) (environment-ref env 'big))))

;; Sixty functions, and each calls the one before it twice.  They are short, and no part of them
;; is a new function: only the calls themselves can be counted.
(define calls
  (let loop ((i 0) (last '(fun ((x Nat)) x)))
    (let ((c (string->symbol (string-append "c" (number->string i)))))
      `(let ((,c (-> Nat Nat) ,last)) ,(if (= i 60) `(,c 0) (loop (+ i 1) `(fun ((x Nat)) (,c (,c x)))))))))
(test-equal "sixty functions, each of which calls the last one twice" gave-up
  (outcome (whnf (start) (core->term calls))))

;; The same by functions, in a constructor.  To type it is quick, but what comes out
;; when it is computed doubles, and the kernel looks through that for the type T.
(define field
  (let loop ((i 0) (arg 'Nat))
    (if (= i 60)
        `(-> ,arg T)
        (let ((x (string->symbol (string-append "x" (number->string i)))))
          `((fun ((,x Type)) ,(loop (+ i 1) `(-> ,x ,x))) ,arg)))))
(test-equal "a constructor's field that doubles 60 times" (list gave-up #f)
  (let ((env (start)))
    (list (outcome (declare! env `(inductive T () 0 Type (T.mk (-> ,field T))))) (environment-ref env 'T))))

;; 26 parameters, each 0 or not: 2^26 cases.
(define letters '(a b c d e f g h i j k l m n o p q r s t u v w x y z))
(define (maximum names)
  (if (null? (cdr names)) (car names) (list 'max (car names) (maximum (cdr names)))))
(test-equal "a level with 26 parameters" gave-up
  (outcome (declare! (start) `(def big ,letters (Sort (succ (succ ,(maximum letters))))
                                (Sort (succ ,(maximum (reverse letters))))))))

;; T0 at u is Sort u, and each of the others is the one before at a level that
;; holds u twice.
(define (T i) (string->symbol (string-append "T" (number->string i))))
(test-equal "a level that doubles 40 times" gave-up
  (let ((env (start)))
    (declare! env '(def T0 (u) (Sort (succ u)) (Sort u)))
    (do ((i 1 (+ i 1))) ((> i 40))
      (declare! env `(def ,(T i) (u) (Sort (succ u)) (@ ,(T (- i 1)) (max u (imax 1 u))))))
    (outcome (declare! env '(def big () (@ T40 1) Nat)))))

;; Each question starts with a full supply of steps, also after one that gave up.
(set-step-limit! 2000)
(define env (start))
(define sum (core->term '(Pair 1 2)))
(define sum2 (core->term '(Pair 1 1)))
(define questions
  (list (list 'level-substitute
              (lambda () (level-substitute (level-max (level-param 'u) (level-param 'v)) '(u) (list level-one))))
        (list 'level=? (lambda () (level=? (level-param 'u) (level-param 'u))))
        (list 'level<=? (lambda () (level<=? (level-param 'u) (level-max (level-param 'v) (level-param 'u)))))
        (list 'term-args (lambda () (term-args sum)))
        (list 'infer (lambda () (infer env sum)))
        (list 'type-of-checked (lambda () (type-of-checked env sum)))
        (list 'whnf (lambda () (whnf env sum)))
        (list 'whnf-core (lambda () (whnf-core env sum)))
        (list 'def-eq? (lambda () (def-eq? env sum sum2)))
        (list 'prop? (lambda () (prop? env nat)))
        (list 'add-axiom! (lambda () (add-axiom! env 'a1 '() nat)))
        (list 'add-definition! (lambda () (add-definition! env 'a2 '() nat sum)))
        (list 'add-opaque! (lambda () (add-opaque! env 'a5 '() nat sum)))
        (list 'add-inductive! (lambda () (add-inductive! env 'a4 '() 0 (core->term 'Type) '())))
        (list 'add-theorem!
              (lambda () (add-theorem! env 'a3 '() (core->term 'True) (core->term 'True.intro))))))
(test-equal "after giving up, each question is answered"
  (map (lambda (q) (list gave-up (car q) 'accepted)) questions)
  (map (lambda (q)
         (let ((before (outcome (declare! env big))))
           (list before (car q) (outcome ((cadr q))))))
       questions))
(set-step-limit! 5000000)

(test-end)
