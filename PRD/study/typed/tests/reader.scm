;;; The reader of the file checker: it has to read what `read` reads, know the places, and say what
;;; is wrong with a text that is broken.
(import (scheme base) (scheme write) (scheme read) (scheme char) (scheme cxr)
        (scheme process-context))
(include "../lib/patina/typed/lists.scm" "../lib/patina/typed/reader.scm")
(define wrong 0)
(define count 0)
(define (data-in text) (map car (read-everything (open-input-string text))))
(define (all-of text)                   ; the same with `read`
  (let ((p (open-input-string text)))
    (let next ()
      (let ((d (read p))) (if (eof-object? d) '() (cons d (next)))))))
(define (compare text)
  (set! count (+ count 1))
  (let ((ours (guard (e (#t (list 'error (error-object-message e)))) (data-in text)))
        (theirs (all-of text)))
    (if (not (equal? ours theirs))
        (begin (set! wrong (+ wrong 1)) (write text) (display " is ") (write ours)
               (display " and not ") (write theirs) (newline)))))
(for-each compare
  '("" "  ; only a comment" "a" "a b" "(a b . c)" "(a . (b . (c . ())))" "( a (b) () )"
    "#(1 #(2) ())"
    "#u8(0 255 7)" "'a `(b ,c ,@d) ''e" "' a" "#t #f #true #false" "\"a\\n\\t\\\\\\\"b\""
    "\"one \\x41; two\"" "\"a line \\\n     goes on\"" "\"two\nlines\""
    "#\\a #\\A #\\( #\\) #\\; #\\\" #\\space #\\newline #\\tab #\\null #\\delete #\\x #\\x41"
    "#\\alarm #\\backspace #\\escape #\\return (#\\a)" "|a b| |a\\x41;| ||"
    "1 -1 +1 1/2 -3/4 1.5 .5 -.5 1. 1e3 1.5e-3 #xff #b101 #o17 #d10 #e1.5 #i1/2 #x-1A"
    "+ - ... -> a->b +a -a .a ..a -- - 1" "+inf.0 -inf.0"
    "#| a comment #| in another |# |# a" "a #;(b c) d" "(a #;b)" "(a #;b c)" "#;#;a b c"
    "(a . b #;c)" "(a . #;b c)"
    "a;b\nc" "(a;b)\n)" "\"a;b\"" "a'b" "a,b" "1'b" "a\"b\"" "(a)(b)" "\"a\"\"b\"" "'()"
    "!$%&*/:<=>?^_~"
    "#!no-fold-case ABC" "é \"é\" #\\λ" "(define (f x) ; adds one\n  (+ x 1))\n(f 5)\n"))
;; Two texts that chibi reads in another way, and a script.
(for-each (lambda (text data)
            (if (not (equal? (data-in text) data)) (begin (set! wrong (+ wrong 1)) (display text))))
          '("a|b c|d" "+.a" "#!/usr/bin/env patina\n(display 1)")
          (list (map string->symbol '("a" "b c" "d")) (list (string->symbol "+.a"))
                '((display 1))))
(define (say . l) (for-each display l) (newline))
(say count " texts, " wrong " read in another way")

;;; Where things stand: for each pair, its line and column, and what the text has there.
(define (rest-of-line text line column)
  (let ((p (open-input-string text)))
    (do ((i 1 (+ i 1))) ((= i line)) (read-line p))
    (let ((l (read-line p))) (substring l (- column 1) (string-length l)))))
(define (places text)
  (for-each
   (lambda (d+p)
     (let walk ((d (car d+p)))
       (if (pair? d)
           (let* ((p (place-of d d+p)) (line (vector-ref p 0)) (column (vector-ref p 1)))
             (say line ":" column " " (rest-of-line text line column))
             (for-each walk (filter pair? d))))))
   (read-everything (open-input-string text))))
(places "(define (f x)\n  (if (null? x)\n      '()\n      (g (car x) #| here |# (h x))))\n  (f 1)")

;;; Broken texts.
(for-each
 (lambda (text)
   (write text) (display ": ")
   (say (guard (e (#t (error-object-message e))) (data-in text) "no complaint")))
 '("(a (b c)" "(a))" ")" "\"abc" "|abc" "#| abc" "(a . )" "(a . b c)" "(. a)" ". a" "'" "(a ')" "#;"
   "#\\nosuchname" "#(1 . 2)" "#u8(1 a)" "#u8(256)" "#<a>" "#z" "#0=(a)" "#!fold-case A" "a #!eof b"
   "\"\\q\"" "\"\\x41\"" "\"\\x41" "\"\\xyz;\"" "\"\\  a\"" "#\\" "#\\xD800" "\"\\" "(a . (b)"
   "(a #;)" "'. a"
   "a\n(b\n  (c d)\n  \"e"))
(exit (if (= wrong 0) 0 1))
